//! Offline identity, mobile and email checks backed by dedicated validation crates.
//!
//! These checks do not verify identity ownership, phone activation or email delivery.
//! Blank values are invalid; callers decide whether an optional field may be omitted.

use phonenumber::{Type, country, metadata::DATABASE};
use validator::ValidateEmail;

/// Common validators that trim surrounding whitespace without changing stored input.
pub struct Validator;

impl Validator {
    /// Checks an 18-character mainland resident identity number using `idcard`.
    ///
    /// Accepts a lowercase `x` check character and validates the calendar date and
    /// GB 11643 checksum. Does not check region issuance, future dates or ownership.
    /// Legacy 15-digit numbers are rejected rather than automatically upgraded.
    pub fn is_cn_identity_number(value: &str) -> bool {
        let value = value.trim();
        let bytes = value.as_bytes();
        // The dependency slices UTF-8 by byte offset; reject non-ASCII input first.
        if bytes.len() != 18
            || !bytes[..17].iter().all(u8::is_ascii_digit)
            || !(bytes[17].is_ascii_digit() || matches!(bytes[17], b'X' | b'x'))
        {
            return false;
        }
        idcard::validate(value)
    }

    /// Checks an 11-digit mainland mobile number against libphonenumber metadata.
    ///
    /// Country prefixes, separators, landlines and non-ASCII digits are rejected.
    /// A valid range does not prove that a number is assigned or reachable.
    pub fn is_cn_mobile(value: &str) -> bool {
        let value = value.trim();
        if value.len() != 11 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        phonenumber::parse(Some(country::CN), value).is_ok_and(|number| {
            number.country().id() == Some(country::CN)
                && number.is_valid()
                && matches!(
                    number.number_type(&DATABASE),
                    Type::Mobile | Type::FixedLineOrMobile
                )
        })
    }

    /// Checks email syntax using the existing `validator` crate, without network I/O.
    pub fn is_email(value: &str) -> bool {
        value.trim().validate_email()
    }
}

#[cfg(test)]
mod tests {
    use super::Validator;

    /// Public examples and a synthetic leap day cover numeric and X check characters.
    #[test]
    fn accepts_standard_identity_examples() {
        for value in [
            "11010519491231002X",
            "11010519491231002x",
            "440524188001010014",
            "110105200002290013",
            " \t11010519491231002X\r\n",
        ] {
            assert!(Validator::is_cn_identity_number(value));
        }
    }

    /// Wrong check characters remain invalid even when the other fields are valid.
    #[test]
    fn rejects_identity_checksum_mismatches() {
        for value in ["110105194912310021", "440524188001010015"] {
            assert!(!Validator::is_cn_identity_number(value));
        }
    }

    /// A valid checksum alone must not make an impossible birthday acceptable.
    #[test]
    fn rejects_invalid_identity_dates() {
        for value in ["110105200002300015", "110105200102290010"] {
            assert!(!Validator::is_cn_identity_number(value));
        }
    }

    /// Legacy IDs, extra digits and internal formatting never get normalized into IDs.
    #[test]
    fn rejects_identity_length_and_character_errors() {
        for value in [
            "",
            " \t\n",
            "110105491231002",
            "11010519491231002",
            "110105194912310002X",
            "11010519491231002A",
            "1101051949123100OX",
            "110105 19491231002X",
            "11010519491231002X\0",
        ] {
            assert!(!Validator::is_cn_identity_number(value));
        }
    }

    /// Multibyte text must return false before dependency byte slicing can panic.
    #[test]
    fn rejects_unicode_identity_input_without_panicking() {
        for value in [
            "中中中中中中",
            "12345中1234567890",
            "１１０１０５１９４９１２３１００２Ｘ",
            "11010519491231002×",
            "11010519491231002\u{200b}X",
        ] {
            assert!(!Validator::is_cn_identity_number(value));
        }
    }

    /// Mainland mobile syntax is checked using the library's numbering metadata.
    #[test]
    fn accepts_mainland_mobile_numbers() {
        assert!(Validator::is_cn_mobile("13800138000"));
        assert!(Validator::is_cn_mobile(" 13800138000 "));
        assert!(Validator::is_cn_mobile("19912345678"));
    }

    /// The API stays limited to unformatted mainland mobile numbers.
    #[test]
    fn rejects_other_phone_formats_and_invalid_ranges() {
        for value in [
            "",
            "+8613800138000",
            "8613800138000",
            "00298211234",
            "138 0013 8000",
            "1380013800",
            "12800138000",
            "01088886666",
            "１３８００１３８０００",
            "1380013800a",
        ] {
            assert!(!Validator::is_cn_mobile(value));
        }
    }

    /// Email checks preserve common tagged addresses and trim surrounding whitespace.
    #[test]
    fn accepts_email_addresses() {
        for value in [
            "user@example.com",
            "user+tag@sub.example.com",
            " user@example.com ",
        ] {
            assert!(Validator::is_email(value));
        }
    }

    /// Missing components, display-name wrappers and embedded whitespace are invalid.
    #[test]
    fn rejects_invalid_email_addresses() {
        for value in [
            "",
            "user@",
            "@example.com",
            "user@@example.com",
            "user name@example.com",
            "User <user@example.com>",
            "user@exa mple.com",
        ] {
            assert!(!Validator::is_email(value));
        }
    }
}
