//! Keep the firmware allowlist and the panel geometry used by touch together.
use lichess_ink::Screen;
use std::io::{self, Error, ErrorKind};

pub(super) const SCREEN: Screen = Screen::new(1264, 1680);
// Libra 2 is the only admitted model. No higher default has been measured.
pub(super) const SEARCH_THREADS: u8 = 1;
const FIRMWARE: &str = "4.38.23852";

pub(super) fn identify(version: &str) -> io::Result<Screen> {
    let mut fields = version.trim().split(',');
    let firmware = fields.nth(2);
    let model = fields.nth(2);
    match (model, firmware) {
        (Some("00000000-0000-0000-0000-000000000388"), Some(FIRMWARE)) => {
            diagnostic!(
                "Kobo Libra 2 model 388 firmware {FIRMWARE}, {}x{}, search threads {SEARCH_THREADS}",
                SCREEN.width,
                SCREEN.height
            );
            Ok(SCREEN)
        }
        _ => {
            diagnostic!("Unsupported model or firmware");
            Err(Error::new(
                ErrorKind::Unsupported,
                "unknown reader or firmware",
            ))
        }
    }
}

#[test]
fn only_validated_model_and_firmware_select_a_screen() {
    let version = "serial,,4.38.23852,,,00000000-0000-0000-0000-000000000388";
    let screen = identify(version).unwrap();
    assert_eq!((screen.width, screen.height), (1264, 1680));
    for invalid in [
        "",
        &version.replace("388", "389"),
        &version.replace("23852", "23853"),
    ] {
        assert_eq!(
            identify(invalid).err().unwrap().kind(),
            ErrorKind::Unsupported
        );
    }
}
