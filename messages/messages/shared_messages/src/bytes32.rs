use alloy_primitives::{Address, U256};

pub trait ToBytes32 {
    fn to_bytes32(&self, right_pad: bool) -> [u8; 32];
}

impl ToBytes32 for Address {
    fn to_bytes32(&self, right_pad: bool) -> [u8; 32] {
        to_bytes32(self, right_pad)
    }
}

impl ToBytes32 for U256 {
    fn to_bytes32(&self, right_pad: bool) -> [u8; 32] {
        let self_bytes: [u8; 32] = self.to_be_bytes();
        let mut out = [0u8; 32];

        if right_pad {
            let start = self_bytes.iter().position(|&b| b != 0).unwrap_or(31);
            let len = 32 - start;
            out[..len].copy_from_slice(&self_bytes[start..]);
        } else {
            out.copy_from_slice(&self_bytes);
        }

        out
    }
}

pub fn to_bytes32<T>(value: &T, right_pad: bool) -> [u8; 32]
where
    T: AsRef<[u8]> + ?Sized,
{
    let mut result = [0u8; 32];
    let value_bytes = value.as_ref();

    if right_pad {
        result[0..value_bytes.len()].copy_from_slice(value_bytes);
    } else {
        result[32 - value_bytes.len()..].copy_from_slice(value_bytes);
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_primitives::address;
    use alloy_primitives::hex;

    #[test]
    fn test_to_bytes32_checksum_address() {
        let address = address!("6DF956123aa80eBD5178d4d579c810ff352dF724");
        let bytes32 = address.to_bytes32(true);
        let expected = hex!("6df956123aa80ebd5178d4d579c810ff352df724000000000000000000000000");
        assert_eq!(bytes32, expected);
    }

    #[test]
    fn test_to_bytes32_lower_address() {
        let address = address!("6df956123aa80ebd5178d4d579c810ff352df724");
        let bytes32 = address.to_bytes32(true);
        let expected = hex!("6df956123aa80ebd5178d4d579c810ff352df724000000000000000000000000");
        assert_eq!(bytes32, expected);
    }

    #[test]
    fn test_to_bytes32_address_left_pad() {
        let address = address!("6DF956123aa80eBD5178d4d579c810ff352dF724");
        let bytes32 = address.to_bytes32(false);
        let expected = hex!("0000000000000000000000006DF956123aa80eBD5178d4d579c810ff352dF724");
        assert_eq!(bytes32, expected);
    }

    #[test]
    fn test_to_bytes32_uint256_left_pad() {
        let value = U256::from(0x1234_u64);
        let bytes32 = value.to_bytes32(false);
        let mut expected = [0u8; 32];
        expected[30] = 0x12;
        expected[31] = 0x34;
        assert_eq!(expected.len(), 32);
        assert_eq!(
            bytes32, expected,
            "Left-padding did not match expected bytes32"
        );
    }

    #[test]
    fn test_to_bytes32_uint256_right_pad() {
        let value = U256::from(0x1234_u64);
        let bytes32 = value.to_bytes32(true);
        let mut expected = [0u8; 32];
        expected[0] = 0x12;
        expected[1] = 0x34;
        assert_eq!(expected.len(), 32);
        assert_eq!(
            bytes32, expected,
            "Right-padding did not match expected bytes32"
        );
    }
}
