use base32;
use std::time::{Duration, SystemTime, SystemTimeError, UNIX_EPOCH};
use thiserror::Error;
use totp_lite::{Sha1, Sha256, Sha512, totp_custom};
use url::Url;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::db::Entry;

const DEFAULT_PERIOD: u64 = 30;
const DEFAULT_DIGITS: u32 = 6;

/// Choices of hash algorithm for TOTP
#[derive(Debug, Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub enum TOTPAlgorithm {
    /// SHA-1 hash algorithm (default)
    Sha1,

    /// SHA-256 hash algorithm
    Sha256,

    /// SHA-512 hash algorithm
    Sha512,
}

impl std::str::FromStr for TOTPAlgorithm {
    type Err = TOTPError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.eq_ignore_ascii_case("SHA1") {
            Ok(TOTPAlgorithm::Sha1)
        } else if s.eq_ignore_ascii_case("SHA256") {
            Ok(TOTPAlgorithm::Sha256)
        } else if s.eq_ignore_ascii_case("SHA512") {
            Ok(TOTPAlgorithm::Sha512)
        } else {
            Err(TOTPError::BadAlgorithm(s.to_string()))
        }
    }
}

/// Time-based one time password settings
#[derive(Debug, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct TOTP {
    /// The label for this TOTP
    pub label: Option<String>,

    /// The issuer of this TOTP, if specified
    pub issuer: Option<String>,

    /// The period (in seconds) for which a generated code is valid
    pub period: u64,

    /// The number of digits in the generated code
    pub digits: u32,

    /// The hash algorithm to use when generating codes
    pub algorithm: TOTPAlgorithm,

    /// The secret key for this TOTP, decoded from base32
    secret: Vec<u8>,
}

/// A generated one time password
pub struct OTPCode {
    /// The generated code as a string of digits
    pub code: String,

    /// The duration for which this code is still valid
    pub valid_for: Duration,

    /// The period (in seconds) for which codes are generated for the TOTP that produced this code
    pub period: Duration,
}

impl std::fmt::Display for OTPCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Code: {}, valid for: {}/{}s",
            self.code,
            self.valid_for.as_secs(),
            self.period.as_secs(),
        )
    }
}

/// Errors while processing a TOTP specification
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum TOTPError {
    /// Errors parsing integer fields in the TOTP URL (e.g. period, digits)
    #[error(transparent)]
    IntFormat(#[from] std::num::ParseIntError),

    /// A required field is missing from the TOTP URL query parameters
    #[error("Missing TOTP field: {}", _0)]
    MissingField(&'static str),

    /// Errors related to getting system time
    #[error(transparent)]
    Time(#[from] SystemTimeError),

    /// Errors decoding the base32-encoded secret key
    #[error("Base32 decoding error")]
    Base32,

    /// No OTP record found in the entry
    #[error("No OTP record found")]
    NoRecord,

    /// The URL scheme in the TOTP URL is not "otpauth"
    #[error("Bad URL scheme: '{}'", _0)]
    BadScheme(String),

    /// The hash algorithm specified in the TOTP URL is not recognized or supported
    #[error("Bad hash algorithm: '{}'", _0)]
    BadAlgorithm(String),
}

impl std::str::FromStr for TOTP {
    type Err = TOTPError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut label = None;
        let mut secret: Option<Zeroizing<String>> = None;
        let mut issuer: Option<String> = None;
        let mut period: u64 = DEFAULT_PERIOD;
        let mut digits: u32 = DEFAULT_DIGITS;
        let mut algorithm: TOTPAlgorithm = TOTPAlgorithm::Sha1;

        if let Ok(parsed) = Url::parse(s) {
            if parsed.scheme() != "otpauth" {
                return Err(TOTPError::BadScheme(parsed.scheme().to_string()));
            }

            if parsed.scheme() != "otpauth" {
                return Err(TOTPError::BadScheme(parsed.scheme().to_string()));
            }

            let query_pairs = parsed.query_pairs();

            label = Some(parsed.path().trim_start_matches("/").to_string());

            for pair in query_pairs {
                let (k, v) = pair;
                match k.as_ref() {
                    "secret" => secret = Some(Zeroizing::new(v.into_owned())),
                    "issuer" => issuer = Some(v.to_string()),
                    "period" => period = v.parse()?,
                    "digits" => digits = v.parse()?,
                    "algorithm" => algorithm = v.parse()?,
                    _ => {}
                }
            }
        } else {
            secret = Some(Zeroizing::new(s.to_string()));
        }

        let mut secret = secret.ok_or(TOTPError::MissingField("secret"))?;
        // Base32 is case-insensitive; providers also hand out lowercase or space-grouped secrets.
        secret.retain(|c| !c.is_whitespace());
        secret.make_ascii_uppercase();

        let secret =
            base32::decode(base32::Alphabet::Rfc4648 { padding: true }, &secret).ok_or(TOTPError::Base32)?;

        Ok(TOTP {
            label,
            secret,
            issuer,
            period,
            digits,
            algorithm,
        })
    }
}

impl TOTP {
    /// Create TOTP
    pub fn new(mut secret: String) -> Result<Self, TOTPError> {
        // Base32 is case-insensitive; providers also hand out lowercase or space-grouped secrets.
        secret.retain(|c| !c.is_whitespace());
        secret.make_ascii_uppercase();

        let data =
            base32::decode(base32::Alphabet::Rfc4648 { padding: true }, &secret).ok_or(TOTPError::Base32)?;

        secret.zeroize();

        Ok(TOTP {
            label: None,
            issuer: None,
            period: DEFAULT_PERIOD,
            digits: DEFAULT_DIGITS,
            algorithm: TOTPAlgorithm::Sha1,
            secret: data,
        })
    }

    /// Get the one-time code for a specific unix timestamp
    pub fn value_at(&self, time: u64) -> OTPCode {
        let code = match self.algorithm {
            TOTPAlgorithm::Sha1 => totp_custom::<Sha1>(self.period, self.digits, &self.secret, time),
            TOTPAlgorithm::Sha256 => totp_custom::<Sha256>(self.period, self.digits, &self.secret, time),
            TOTPAlgorithm::Sha512 => totp_custom::<Sha512>(self.period, self.digits, &self.secret, time),
        };

        let valid_for = Duration::from_secs(self.period - (time % self.period));

        OTPCode {
            code,
            valid_for,
            period: Duration::from_secs(self.period),
        }
    }

    /// Get the current one-time code
    pub fn value_now(&self) -> Result<OTPCode, SystemTimeError> {
        let time: u64 = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        Ok(self.value_at(time))
    }

    /// Get the base32-encoded secret key for this TOTP
    pub fn get_secret(&self) -> String {
        base32::encode(base32::Alphabet::Rfc4648 { padding: true }, &self.secret)
    }

    /// Serialized return url
    /// Returns secret if label is missing
    /// Space delimitation and size status of secret are lost
    pub fn to_url(&self) -> String {
        if let Some(label) = &self.label {
            #[allow(clippy::expect_used, clippy::missing_panics_doc)]
            let mut url =
                Url::parse(&format!("otpauth://totp/{}", label)).expect("Unexpected url parsing failure");

            url.query_pairs_mut().append_pair("secret", &self.get_secret());

            if let Some(issuer) = &self.issuer {
                url.query_pairs_mut().append_pair("issuer", issuer);
            }
            url.query_pairs_mut()
                .append_pair("period", &self.period.to_string())
                .append_pair("digits", &self.digits.to_string())
                .append_pair(
                    "algorithm",
                    match self.algorithm {
                        TOTPAlgorithm::Sha1 => "SHA1",
                        TOTPAlgorithm::Sha256 => "SHA256",
                        TOTPAlgorithm::Sha512 => "SHA512",
                    },
                );

            url.to_string()
        } else {
            self.get_secret()
        }
    }
}

impl Entry {
    /// Convenience method for getting a TOTP from this entry
    pub fn get_otp(&self) -> Result<TOTP, TOTPError> {
        self.get_raw_otp_value().ok_or(TOTPError::NoRecord)?.parse()
    }
}

#[cfg(test)]
mod kdbx4_otp_tests {
    use super::{TOTP, TOTPAlgorithm, TOTPError};
    use crate::{db::Database, key::DatabaseKey};
    use std::{fs::File, path::Path};

    #[test]
    fn kdbx4_entry() -> Result<(), Box<dyn std::error::Error>> {
        // KDBX4 database format Base64 encodes ExpiryTime (and all other XML timestamps)
        let path = Path::new("tests/resources/test_db_kdbx4_with_totp_entry.kdbx");
        let db = Database::open(&mut File::open(path)?, DatabaseKey::new().with_password("test"))?;

        let otp_str =
            "otpauth://totp/KeePassXC:none?secret=JBSWY3DPEHPK3PXP&period=30&digits=6&issuer=KeePassXC";

        let root = db.root();
        let entry = root
            .entry_by_name("this entry has totp")
            .ok_or("Entry not found")?;
        assert_eq!(entry.get_title(), Some("this entry has totp"));
        assert_eq!(entry.get_raw_otp_value(), Some(otp_str));

        Ok(())
    }

    #[test]
    fn totp_default() -> Result<(), TOTPError> {
        let otp_str =
            "otpauth://totp/KeePassXC:none?secret=JBSWY3DPEHPK3PXP&period=30&digits=6&issuer=KeePassXC";

        let expected = TOTP {
            label: Some("KeePassXC:none".to_string()),
            secret: b"Hello!\xDE\xAD\xBE\xEF".to_vec(),
            issuer: Some("KeePassXC".to_string()),
            period: 30,
            digits: 6,
            algorithm: TOTPAlgorithm::Sha1,
        };

        assert_eq!(otp_str.parse::<TOTP>()?, expected);

        Ok(())
    }

    #[test]
    fn totp_get_secret() -> Result<(), TOTPError> {
        let otp_str =
            "otpauth://totp/KeePassXC:none?secret=JBSWY3DPEHPK3PXP&period=30&digits=6&issuer=KeePassXC";

        let otp = otp_str.parse::<TOTP>()?;

        assert_eq!(otp.get_secret(), "JBSWY3DPEHPK3PXP".to_string());

        Ok(())
    }

    #[test]
    fn totp_sha512() -> Result<(), TOTPError> {
        let otp_str = "otpauth://totp/sha512%20totp:none?secret=GEZDGNBVGY%3D%3D%3D%3D%3D%3D&period=30&digits=6&issuer=sha512%20totp&algorithm=SHA512";

        let expected = TOTP {
            label: Some("sha512%20totp:none".to_string()),
            secret: b"123456".to_vec(),
            issuer: Some("sha512 totp".to_string()),
            period: 30,
            digits: 6,
            algorithm: TOTPAlgorithm::Sha512,
        };

        assert_eq!(otp_str.parse::<TOTP>()?, expected);

        Ok(())
    }

    #[test]
    fn totp_value() {
        let totp = TOTP {
            label: Some("KeePassXC:none".to_string()),
            secret: b"Hello!\xDE\xAD\xBE\xEF".to_vec(),
            issuer: Some("KeePassXC".to_string()),
            period: 30,
            digits: 6,
            algorithm: TOTPAlgorithm::Sha1,
        };

        assert_eq!(totp.value_at(1234).code, "806863")
    }

    #[test]
    fn totp_lenient_secret_and_algorithm_case() -> Result<(), TOTPError> {
        let otp =
            "otpauth://totp/X:a?secret=jbsw%20y3dp%20ehpk%203pxp&digits=6&algorithm=sha1".parse::<TOTP>()?;
        assert_eq!(otp.get_secret(), "JBSWY3DPEHPK3PXP");
        assert_eq!(otp.algorithm, TOTPAlgorithm::Sha1);
        assert_eq!(otp.value_at(1234).code, "806863");

        let otp = "otpauth://totp/X:a?secret=jbsw+y3dp+ehpk+3pxp&algorithm=sha256".parse::<TOTP>()?;
        assert_eq!(otp.get_secret(), "JBSWY3DPEHPK3PXP");
        assert_eq!(otp.algorithm, TOTPAlgorithm::Sha256);

        let otp = "otpauth://totp/X:a?secret=GEZDGNBVGY&algorithm=Sha512".parse::<TOTP>()?;
        assert_eq!(otp.algorithm, TOTPAlgorithm::Sha512);

        Ok(())
    }

    #[test]
    fn totp_bad() {
        assert!(matches!(
            "not base32 string 1".parse::<TOTP>(),
            Err(TOTPError::Base32)
        ));

        assert!(matches!(
            "http://totp/sha512%20totp:none?secret=GEZDGNBVGY%3D%3D%3D%3D%3D%3D&period=30&digits=6&issuer=sha512%20totp&algorithm=SHA512".parse::<TOTP>(),
            Err(TOTPError::BadScheme(_))
        ));

        assert!(matches!(
            "otpauth://totp/sha512%20totp:none?secret=GEZDGNBVGY%3D%3D%3D%3D%3D%3D&period=30&digits=6&issuer=sha512%20totp&algorithm=SHA123".parse::<TOTP>(),
            Err(TOTPError::BadAlgorithm(_))
        ));

        assert!(matches!(
            "otpauth://missing_fields".parse::<TOTP>(),
            Err(TOTPError::MissingField("secret"))
        ));
    }

    #[test]
    fn totp_minimal() -> Result<(), TOTPError> {
        let otp_str = "otpauth://totp/KeePassXC:none?secret=JBSWY3DPEHPK3PXP&period=30&digits=6";

        let expected = TOTP {
            label: Some("KeePassXC:none".to_string()),
            secret: b"Hello!\xDE\xAD\xBE\xEF".to_vec(),
            issuer: None,
            period: 30,
            digits: 6,
            algorithm: TOTPAlgorithm::Sha1,
        };

        assert_eq!(otp_str.parse::<TOTP>()?, expected);

        Ok(())
    }

    #[test]
    fn totp_secret() -> Result<(), TOTPError> {
        let otp_str = "JBSWY3DPEHPK3PXP";

        let expected = TOTP {
            label: None,
            secret: b"Hello!\xDE\xAD\xBE\xEF".to_vec(),
            issuer: None,
            period: 30,
            digits: 6,
            algorithm: TOTPAlgorithm::Sha1,
        };

        assert_eq!(otp_str.parse::<TOTP>()?, expected);

        Ok(())
    }

    #[test]
    fn totp_to_url() {
        let otp_str = "otpauth://totp/KeePassXC:none?secret=JBSWY3DPEHPK3PXP&period=30&digits=6";

        let totp = otp_str.parse::<TOTP>().unwrap();

        let otp_str2 = totp.to_url();

        let totp2 = otp_str2.parse::<TOTP>().unwrap();

        assert_eq!(totp2.secret, totp.secret);
        assert_eq!(totp2.label, totp.label);
        assert_eq!(totp2.issuer, totp.issuer);
        assert_eq!(totp2.period, totp.period);
        assert_eq!(totp2.digits, totp.digits);
        assert_eq!(totp2.algorithm, totp.algorithm);
    }

    #[test]
    fn totp_to_url_by_secret() {
        let otp_str = "JBSWY3DPEHPK3PXP";

        let totp = otp_str.parse::<TOTP>().unwrap();

        let otp_str2 = totp.to_url();

        let totp2 = otp_str2.parse::<TOTP>().unwrap();

        assert_eq!(totp2.secret, totp.secret);
        assert_eq!(totp2.label, totp.label);
        assert_eq!(totp2.issuer, totp.issuer);
        assert_eq!(totp2.period, totp.period);
        assert_eq!(totp2.digits, totp.digits);
        assert_eq!(totp2.algorithm, totp.algorithm);
    }
}
