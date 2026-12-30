use serde::Serialize;

/// Generate signable bytes from a Serializable data payload
///
/// **Warning:**
/// This only work if:
/// - new fields are added at the end of the message
/// - old fields are not removed/moved around
///
/// If you want more control, you need to have a custom implementation for your message type  
pub fn encode_signable<T, V>(
    data: &T,
    data_protocol_version: &V,
    code_protocol_version: &V,
) -> anyhow::Result<Vec<u8>>
where
    T: Sized + Serialize,
    V: PartialOrd,
{
    if *code_protocol_version < *data_protocol_version {
        anyhow::bail!("Unsupported protocol version")
    }

    let payload = serde_json::to_string(data)?;
    let payload = payload.replace(" ", "").replace("\r", "").replace("\n", "");

    // println!("payload: {}", payload);

    Ok(payload.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Serialize;

    #[derive(Serialize)]
    struct TestData {
        // Version
        protocol_version: u8,
        // Version 0
        field1: String,
        field2: u64,
        // Version 1
        field3: bool,
    }

    #[test] // current data + current code => ok
    fn test_encode_signable_with_current_version() {
        let test_data = TestData {
            field1: "test".to_string(),
            field2: 42,
            protocol_version: 1,
            field3: true,
        };

        let result = encode_signable(&test_data, &test_data.protocol_version, &1);
        assert!(
            result.is_ok(),
            "Should serialize successfully with current code version"
        );

        let bytes = result.unwrap();
        assert!(!bytes.is_empty(), "Serialized bytes should not be empty");
    }

    #[test] // old data + current code => ok
    fn test_encode_signable_with_old_data_version() {
        let test_data = TestData {
            field1: "test".to_string(),
            field2: 42,
            protocol_version: 0,
            field3: true,
        };

        let result = encode_signable(&test_data, &test_data.protocol_version, &1);
        assert!(
            result.is_ok(),
            "Should serialize successfully with newest code"
        );

        let bytes = result.unwrap();
        assert!(!bytes.is_empty(), "Serialized bytes should not be empty");
    }

    #[test] // new data + old code => error
    fn test_encode_signable_with_unknown_version() {
        let test_data = TestData {
            field1: "test".to_string(),
            field2: 42,
            protocol_version: 1,
            field3: true,
        };

        let result = encode_signable(&test_data, &test_data.protocol_version, &0);
        assert!(result.is_err(), "Should fail with Unknown protocol version");

        let error = result.unwrap_err();
        assert!(
            error.to_string().contains("Unsupported protocol version"),
            "Error message should indicate unsupported protocol version"
        );
    }
}
