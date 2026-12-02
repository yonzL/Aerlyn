//! 2.4.0 `FEC_RS` 码后端：GF(256) 上的 Cauchy Reed–Solomon 擦除码。
//!
//! 与 XOR 后端的关系是「可选档」而不是替换：XOR 每组只能救 1 片，RS 能救 `m`
//! 片。两者共用同一个 20 B DATAGRAM 头，靠 `flags` 的 `PARITY_RS` 位区分，
//! 组大小 `G` 仍写在 `reserved` 里。
//!
//! 参数固定为规范允许的范围：码元域多项式 `0x11d`，单组数据片 `k ≤ 64`，
//! 校验片 `1 ≤ m ≤ 4`（每组最多 4 个校验片，与 `flags` bit8–15 的取值域一致）。
//!
//! 单擦除走一次除法（不做矩阵求逆）；多擦除做有界消元（≤ 4×4）。

use std::fmt;

/// 码元域多项式 `x^8 + x^4 + x^3 + x^2 + 1`。
pub const GF_POLY: u16 = 0x11d;
/// 单组最多的校验片数；与 `flags` 高字节的取值域一致。
pub const MAX_RS_PARITY: usize = 4;
/// 单组最多的数据片数；与 DATAGRAM 头的组大小上限一致。
pub const MAX_RS_DATA: usize = 64;

/// 擦除码错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FecError {
    /// `k` 或 `m` 超出允许范围。
    BadParams { data: usize, parity: usize },
    /// 分片长度不一致（调用方必须先补齐）。
    UnevenShards,
    /// 擦除数超过可用校验片数。
    TooManyErasures { missing: usize, parity: usize },
    /// 有校验片缺失或矩阵奇异（理论上不会发生，防御性保留）。
    Singular,
    /// 缺少某个已知数据片或校验片。
    MissingParity,
}

impl fmt::Display for FecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for FecError {}

/// GF(256) 乘法，约简多项式 [`GF_POLY`]。
pub fn gf_mul(a: u8, b: u8) -> u8 {
    let mut a = u32::from(a);
    let mut b = u32::from(b);
    let mut out = 0u32;
    while b > 0 {
        if b & 1 != 0 {
            out ^= a;
        }
        a <<= 1;
        if a & 0x100 != 0 {
            a ^= u32::from(GF_POLY);
        }
        b >>= 1;
    }
    (out & 0xff) as u8
}

/// GF(256) 求逆（`a^(2^8-2)`）；`0` 没有逆元，调用方必须先排除。
pub fn gf_inv(a: u8) -> u8 {
    debug_assert_ne!(a, 0, "0 has no multiplicative inverse");
    // a^254 = a^-1
    let mut result = 1u8;
    let mut base = a;
    let mut exponent = 254u32;
    while exponent > 0 {
        if exponent & 1 != 0 {
            result = gf_mul(result, base);
        }
        base = gf_mul(base, base);
        exponent >>= 1;
    }
    result
}

/// 校验片**槽位数**：Cauchy 的 `y_j = SLOTS + j` 恒用这个常量，
/// 与「本次实际发了几片」无关。
///
/// 这样第 `i` 片校验片的系数只取决于 `(i, j)`：丢掉序号更高的校验片后，
/// 接收端仍能用正确系数还原（2.6.0 用「最大序号 + 1」反推 m，丢片时会
/// 用错系数并**静默产出坏帧**）。
pub const RS_PARITY_SLOTS: usize = MAX_RS_PARITY;

fn cauchy(i: usize, j: usize) -> u8 {
    let x = i as u8;
    let y = (RS_PARITY_SLOTS + j) as u8;
    gf_inv(x ^ y)
}

/// `(k, m)` 参数下的一组 Cauchy 系数，按需计算、不建表（`k*m ≤ 256` 次求逆）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FecRs {
    data: usize,
    parity: usize,
}

impl FecRs {
    pub fn new(data: usize, parity: usize) -> Result<Self, FecError> {
        if data == 0 || data > MAX_RS_DATA || parity == 0 || parity > MAX_RS_PARITY {
            return Err(FecError::BadParams { data, parity });
        }
        // 列数由槽位数决定：`y_j = RS_PARITY_SLOTS + j` 的上界是槽位 + data - 1，
        // 它必须与 `x_i = i`（0..槽位-1）不相交，且都落在 u8 里。
        if data + RS_PARITY_SLOTS > 255 {
            return Err(FecError::BadParams { data, parity });
        }
        Ok(Self { data, parity })
    }

    pub fn data(&self) -> usize {
        self.data
    }

    pub fn parity(&self) -> usize {
        self.parity
    }

    /// 生成 `m` 个校验片。所有数据片必须等长（调用方负责补齐）。
    pub fn encode(&self, shards: &[Vec<u8>]) -> Result<Vec<Vec<u8>>, FecError> {
        if shards.len() != self.data {
            return Err(FecError::BadParams {
                data: shards.len(),
                parity: self.parity,
            });
        }
        let len = shards.first().map_or(0, Vec::len);
        if shards.iter().any(|s| s.len() != len) {
            return Err(FecError::UnevenShards);
        }
        let mut out = Vec::with_capacity(self.parity);
        for i in 0..self.parity {
            let mut parity = vec![0u8; len];
            for (j, shard) in shards.iter().enumerate() {
                let c = cauchy(i, j);
                if c == 0 {
                    continue;
                }
                for (dst, src) in parity.iter_mut().zip(shard) {
                    *dst ^= gf_mul(c, *src);
                }
            }
            out.push(parity);
        }
        Ok(out)
    }

    /// 用可用校验片恢复缺失的数据片。
    ///
    /// `shards` 里 `None` 表示擦除；`parity` 里 `None` 表示该校验片也丢了。
    /// 返回被恢复的片数。
    pub fn decode(
        &self,
        shards: &mut [Option<Vec<u8>>],
        parity: &[Option<Vec<u8>>],
    ) -> Result<usize, FecError> {
        if shards.len() != self.data || parity.len() != self.parity {
            return Err(FecError::BadParams {
                data: shards.len(),
                parity: parity.len(),
            });
        }
        let missing: Vec<usize> = shards
            .iter()
            .enumerate()
            .filter(|(_, s)| s.is_none())
            .map(|(i, _)| i)
            .collect();
        if missing.is_empty() {
            return Ok(0);
        }
        let available: Vec<usize> = parity
            .iter()
            .enumerate()
            .filter(|(_, p)| p.is_some())
            .map(|(i, _)| i)
            .collect();
        if available.len() < missing.len() {
            return Err(FecError::TooManyErasures {
                missing: missing.len(),
                parity: available.len(),
            });
        }
        let rows = &available[..missing.len()];
        let len = shards
            .iter()
            .flatten()
            .map(Vec::len)
            .chain(parity.iter().flatten().map(Vec::len))
            .max()
            .unwrap_or(0);

        // 单擦除：一次除法，不做矩阵求逆。
        if missing.len() == 1 {
            let target = missing[0];
            let row = rows[0];
            let c = cauchy(row, target);
            if c == 0 {
                return Err(FecError::Singular);
            }
            let mut value = parity[row].clone().ok_or(FecError::MissingParity)?;
            for (j, shard) in shards.iter().enumerate() {
                if j == target {
                    continue;
                }
                let Some(shard) = shard else {
                    continue;
                };
                let coeff = cauchy(row, j);
                for (dst, src) in value.iter_mut().zip(shard) {
                    *dst ^= gf_mul(coeff, *src);
                }
            }
            let inv = gf_inv(c);
            for byte in value.iter_mut() {
                *byte = gf_mul(*byte, inv);
            }
            value.resize(len, 0);
            shards[target] = Some(value);
            return Ok(1);
        }

        // 多擦除：对 r×r 子矩阵做有界消元（r ≤ 4）。
        let r = missing.len();
        let mut matrix: Vec<Vec<u8>> = Vec::with_capacity(r);
        let mut rhs: Vec<Vec<u8>> = Vec::with_capacity(r);
        for &row in rows {
            matrix.push(missing.iter().map(|&j| cauchy(row, j)).collect());
            let mut value = parity[row].clone().ok_or(FecError::MissingParity)?;
            value.resize(len, 0);
            for (j, shard) in shards.iter().enumerate() {
                if missing.contains(&j) {
                    continue;
                }
                let Some(shard) = shard else {
                    continue;
                };
                let coeff = cauchy(row, j);
                for (dst, src) in value.iter_mut().zip(shard) {
                    *dst ^= gf_mul(coeff, *src);
                }
            }
            rhs.push(value);
        }

        for col in 0..r {
            let pivot = (col..r)
                .find(|&row| matrix[row][col] != 0)
                .ok_or(FecError::Singular)?;
            if pivot != col {
                matrix.swap(pivot, col);
                rhs.swap(pivot, col);
            }
            let inv = gf_inv(matrix[col][col]);
            for value in matrix[col].iter_mut() {
                *value = gf_mul(*value, inv);
            }
            for byte in rhs[col].iter_mut() {
                *byte = gf_mul(*byte, inv);
            }
            for row in 0..r {
                if row == col || matrix[row][col] == 0 {
                    continue;
                }
                let factor = matrix[row][col];
                let pivot_cells = matrix[col].clone();
                for (cell, pivot_cell) in matrix[row].iter_mut().zip(pivot_cells.iter()) {
                    *cell ^= gf_mul(factor, *pivot_cell);
                }
                let pivot_row = rhs[col].clone();
                for (dst, src) in rhs[row].iter_mut().zip(pivot_row.iter()) {
                    *dst ^= gf_mul(factor, *src);
                }
            }
        }

        for (slot, &target) in missing.iter().enumerate() {
            let mut value = rhs[slot].clone();
            value.resize(len, 0);
            shards[target] = Some(value);
        }
        Ok(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shard(seed: u8, len: usize) -> Vec<u8> {
        (0..len).map(|i| seed.wrapping_add(i as u8)).collect()
    }

    #[test]
    fn gf_arithmetic_matches_the_polynomial() {
        // 0x11d 下 x^8 = x^4 + x^3 + x^2 + 1 = 0x1d。
        assert_eq!(gf_mul(0x80, 0x02), 0x1d);
        assert_eq!(gf_mul(1, 0xAB), 0xAB);
        assert_eq!(gf_mul(0xAB, 0), 0);
        for a in 1u8..=255 {
            let inv = gf_inv(a);
            assert_eq!(gf_mul(a, inv), 1, "a={a:#04x} inv={inv:#04x}");
        }
    }

    #[test]
    fn single_erasure_is_recovered_without_a_matrix() {
        let codec = FecRs::new(4, 1).unwrap();
        let shards: Vec<Vec<u8>> = (0..4).map(|i| shard(i as u8 * 17, 64)).collect();
        let parity = codec.encode(&shards).unwrap();
        let mut received: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
        received[2] = None;
        let recovered = codec
            .decode(
                &mut received,
                &parity.iter().cloned().map(Some).collect::<Vec<_>>(),
            )
            .unwrap();
        assert_eq!(recovered, 1);
        assert_eq!(received[2].as_ref().unwrap(), &shards[2]);
    }

    #[test]
    fn two_erasures_are_recovered_with_two_parity_shards() {
        let codec = FecRs::new(8, 2).unwrap();
        let shards: Vec<Vec<u8>> = (0..8).map(|i| shard(i as u8 * 31, 1080)).collect();
        let parity = codec.encode(&shards).unwrap();
        let mut received: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
        received[1] = None;
        received[6] = None;
        let recovered = codec
            .decode(
                &mut received,
                &parity.iter().cloned().map(Some).collect::<Vec<_>>(),
            )
            .unwrap();
        assert_eq!(recovered, 2);
        assert_eq!(received[1].as_ref().unwrap(), &shards[1]);
        assert_eq!(received[6].as_ref().unwrap(), &shards[6]);
    }

    #[test]
    fn three_erasures_with_two_parity_shards_are_reported() {
        let codec = FecRs::new(8, 2).unwrap();
        let shards: Vec<Vec<u8>> = (0..8).map(|i| shard(i as u8, 32)).collect();
        let parity = codec.encode(&shards).unwrap();
        let mut received: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
        received[0] = None;
        received[3] = None;
        received[7] = None;
        let err = codec
            .decode(
                &mut received,
                &parity.iter().cloned().map(Some).collect::<Vec<_>>(),
            )
            .unwrap_err();
        assert_eq!(
            err,
            FecError::TooManyErasures {
                missing: 3,
                parity: 2
            }
        );
    }

    #[test]
    fn a_lost_parity_shard_still_leaves_the_others_usable() {
        let codec = FecRs::new(4, 3).unwrap();
        let shards: Vec<Vec<u8>> = (0..4).map(|i| shard(i as u8 * 7, 16)).collect();
        let parity = codec.encode(&shards).unwrap();
        let mut received: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
        received[0] = None;
        received[3] = None;
        let parity: Vec<Option<Vec<u8>>> =
            vec![None, Some(parity[1].clone()), Some(parity[2].clone())];
        let recovered = codec.decode(&mut received, &parity).unwrap();
        assert_eq!(recovered, 2);
        assert_eq!(received[0].as_ref().unwrap(), &shards[0]);
        assert_eq!(received[3].as_ref().unwrap(), &shards[3]);
    }

    #[test]
    fn parameters_are_bounded() {
        assert!(FecRs::new(0, 1).is_err());
        assert!(FecRs::new(65, 1).is_err());
        assert!(FecRs::new(8, 0).is_err());
        assert!(FecRs::new(8, MAX_RS_PARITY + 1).is_err());
        assert!(FecRs::new(MAX_RS_DATA, MAX_RS_PARITY).is_ok());
    }

    #[test]
    fn uneven_shards_are_rejected() {
        let codec = FecRs::new(2, 1).unwrap();
        let err = codec.encode(&[vec![0u8; 4], vec![0u8; 5]]).unwrap_err();
        assert_eq!(err, FecError::UnevenShards);
    }
}
