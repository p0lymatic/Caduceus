//! Build channel and display title. Packagers pick the channel with
//! `CADUCEUS_CHANNEL=beta`; source and CI builds stay on the latest code.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const CHANNEL: &str = match option_env!("CADUCEUS_CHANNEL") {
    Some(channel) => channel,
    None => "bleeding-edge",
};

pub fn title() -> String {
    format!("Caduceus ({CHANNEL})")
}

pub fn is_beta() -> bool {
    CHANNEL == "beta" || CHANNEL == "stable"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_names_the_channel() {
        assert!(title().starts_with("Caduceus ("));
        assert!(title().ends_with(')'));
    }
}
