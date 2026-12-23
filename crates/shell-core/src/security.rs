//! Baseline security policy checks for NexusOS configs.

pub const NFTABLES_DEFAULT: &str = include_str!("../../../config/security/nftables.conf");
pub const PAM_BIOMETRIC_DEFAULT: &str =
    include_str!("../../../config/security/pam-nexus-biometric");
pub const RESOLVED_DOT_DEFAULT: &str = include_str!("../../../config/security/resolved-dot.conf");

pub fn has_default_deny_firewall(rules: &str) -> bool {
    rules.contains("policy drop;") && rules.contains("ct state established,related accept")
}

pub fn has_biometric_fallback(pam: &str) -> bool {
    pam.contains("pam_fprintd.so") && pam.contains("pam_howdy.so") && pam.contains("pam_unix.so")
}

pub fn has_dns_over_tls(conf: &str) -> bool {
    conf.contains("DNSOverTLS=")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_security_configs_pass_baseline() {
        assert!(has_default_deny_firewall(NFTABLES_DEFAULT));
        assert!(has_biometric_fallback(PAM_BIOMETRIC_DEFAULT));
        assert!(has_dns_over_tls(RESOLVED_DOT_DEFAULT));
        assert!(!has_default_deny_firewall("policy accept;"));
        assert!(!has_biometric_fallback("pam_fprintd.so")); // missing password fallback
        assert!(!has_dns_over_tls("DNS=1.1.1.1"));
    }
}
