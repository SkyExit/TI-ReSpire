//! Recognize TI-OS document transfer confirmations before dismissing them.

use std::thread;
use std::time::Duration;

use crate::{SCREEN_HEIGHT, SCREEN_WIDTH, ScreenFrame, Session};

const REMOTE_INPUT_SERVICE: u16 = 0x4042;
const DIALOG_DELAY: Duration = Duration::from_millis(250);
const TITLE_WIDTH: usize = 128;
const BUTTON_BLUE: u16 = 0x23d9;

// Binary pixel rows from the German CX II TI-OS transfer dialog titles. A bit
// denotes a dark pixel, starting at the left of the title. Match the title at
// its actual position because the dialog width depends on the document name.
const DOCUMENT_RECEIVED: [u128; 11] = [
    0x00000c00_06000000_00000000_0030003f,
    0x0000cc00_0600000c_00000000_003000ff,
    0x0000cc00_0600000c_00000000_003000e3,
    0xd863ec78_76d8603e_76183b66_3730e1c3,
    0xf8f3ecfc_fef8f03e_fe3c7fe6_33b1f183,
    0x3998ccc4_ce39980c_ce6666e6_31f3b983,
    0x19f8ccf8_c619f80c_c67e6666_31f31983,
    0x19f8ccfc_c619f80c_c67e6666_31f31983,
    0x1818ccec_c618180c_c6066667_3333b8e3,
    0x19f3dcfc_c619f03c_c67c6667_f331f0ff,
    0x18e398d8_c618e038_c6386666_e630e03f,
];
const DOCUMENT_SENT: [u128; 11] = [
    0x0c000000_00000000_00000000_0030003f,
    0x0c000000_0000000c_00000000_003000ff,
    0x0c000000_0000000c_00000000_003000e3,
    0x0d83b0c1_e0c3e03e_76183b66_3730e1c3,
    0x8fc7f1e3_f1e3f03e_fe3c7fe6_33b1f183,
    0xcce67332_7333b80c_ce6666e6_31f3b983,
    0xcc6633f0_f3f3180c_c67e6666_31f31983,
    0xcc6633f3_c3f3180c_c67e6666_31f31983,
    0xcee63033_1033b80c_c6066667_3333b8e3,
    0x8fc633e3_f3e3f03c_c67c6667_f331f0ff,
    0x0d8631c1_e1c3e038_c6386666_e630e03f,
];

// A successful replacement also deletes the verified transaction's old copy.
const DOCUMENT_DELETED: [u128; 11] = [
    0x06000036_30000000_00000000_0030003f,
    0x06000036_3000000c_00000000_003000ff,
    0x06000000_3000000c_00000000_003000e3,
    0x76783c1c_30c3e03e_76183b66_3730e1c3,
    0xfefc7e3e_31e3f03e_fe3c7fe6_33b1f183,
    0xce4e4e77_3333b80c_ce6666e6_31f3b983,
    0xc6061e63_33f3180c_c67e6666_31f31983,
    0xc6067863_33f3180c_c67e6666_31f31983,
    0xc64e6277_3033b80c_c6066667_3333b8e3,
    0xc6fc7e3e_73e3f03c_c67c6667_f331f0ff,
    0xc6783c1c_61c3e038_c6386666_e630e03f,
];

fn dark(pixel: u16) -> bool {
    pixel >> 11 < 16 && (pixel >> 5) & 63 < 32 && pixel & 31 < 16
}

fn title_row(pixels: &[u16]) -> u128 {
    pixels
        .iter()
        .enumerate()
        .fold(0, |row, (x, &pixel)| row | (u128::from(dark(pixel)) << x))
}

fn is_transfer_dialog(frame: &ScreenFrame, removed_previous: bool) -> bool {
    let width = usize::from(SCREEN_WIDTH);
    let height = usize::from(SCREEN_HEIGHT);
    if frame.width != SCREEN_WIDTH
        || frame.height != SCREEN_HEIGHT
        || frame.rgb565.len() != width * height * 2
    {
        return false;
    }
    let pixels: Vec<u16> = frame
        .rgb565
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let rows: Vec<&[u16]> = pixels.chunks_exact(width).collect();

    let titles = [&DOCUMENT_RECEIVED, &DOCUMENT_SENT, &DOCUMENT_DELETED];
    let titles = if removed_previous {
        &titles[..]
    } else {
        &titles[..2]
    };

    for y in 20..height / 2 {
        for x in 0..=width - TITLE_WIDTH {
            // All confirmation titles begin with six dark pixels in the D. Check this
            // inexpensive prefix before comparing the complete text pattern.
            if !rows[y][x..x + 6].iter().copied().all(dark) || dark(rows[y][x + 6]) {
                continue;
            }
            let matches = titles.iter().any(|title| {
                title.iter().enumerate().all(|(line, &expected)| {
                    title_row(&rows[y + line][x..x + TITLE_WIDTH]) == expected
                })
            });
            if matches
                && rows[y - 2][x..x + TITLE_WIDTH]
                    .iter()
                    .all(|&pixel| pixel == u16::MAX)
                && rows[y + 65..y + 85].iter().any(|row| {
                    row.windows(30)
                        .any(|button| button.iter().all(|&pixel| pixel == BUTTON_BLUE))
                })
            {
                return true;
            }
        }
    }
    false
}

impl Session {
    pub(super) fn dismiss_transfer_dialog(&mut self, removed_previous: bool) {
        // TI-OS updates the confirmation asynchronously. Wait for the final
        // notice after the file service has finished, including upload readback.
        thread::sleep(DIALOG_DELAY);
        let Ok(frame) = self.screenshot() else {
            return;
        };
        if !is_transfer_dialog(&frame, removed_previous) {
            return;
        }

        // The NavNet remote-input service accepts a 26-byte key event. Escape
        // dismisses the confirmed dialog and avoids activating its Open button.
        // The file transfer is already complete, so dismissal is best effort.
        // https://github.com/IssamBenAhmed/nspire-analyst/blob/main/crates/libnspire-sys/c_src/services/remote.c
        let result = self.link.service(REMOTE_INPUT_SERVICE, |service| {
            service.send(&[0x01, 0x00, 0x00, 0x80])?;
            let mut escape = [0; 26];
            escape[4..7].copy_from_slice(&[0x08, 0x02, 0x1b]);
            escape[8] = 0x96;
            service.send(&escape)
        });
        if result.is_ok() {
            // Process a pending disconnect reply before reusing the USB session.
            let _ = self.link.drain_pending(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog_frame(title: &[u128], x: usize, with_button: bool) -> ScreenFrame {
        let width = usize::from(SCREEN_WIDTH);
        let height = usize::from(SCREEN_HEIGHT);
        let mut pixels = vec![u16::MAX; width * height];
        let y = 74;
        for (line, row) in title.iter().enumerate() {
            for i in 0..TITLE_WIDTH {
                if row & (1 << i) != 0 {
                    pixels[(y + line) * width + x + i] = 0;
                }
            }
        }
        if with_button {
            pixels[(y + 70) * width + 135..(y + 70) * width + 185].fill(BUTTON_BLUE);
        }
        ScreenFrame {
            width: SCREEN_WIDTH,
            height: SCREEN_HEIGHT,
            rgb565: pixels.into_iter().flat_map(u16::to_le_bytes).collect(),
        }
    }

    #[test]
    fn recognizes_both_transfer_confirmations_at_different_positions() {
        assert!(is_transfer_dialog(
            &dialog_frame(&DOCUMENT_RECEIVED, 69, true),
            false
        ));
        assert!(is_transfer_dialog(
            &dialog_frame(&DOCUMENT_SENT, 45, true),
            false
        ));
    }

    #[test]
    fn only_dismisses_delete_confirmation_after_removing_the_old_copy() {
        let deleted = dialog_frame(&DOCUMENT_DELETED, 46, true);
        assert!(!is_transfer_dialog(&deleted, false));
        assert!(is_transfer_dialog(&deleted, true));
    }

    #[test]
    fn leaves_unrecognized_screens_and_titles_without_a_dialog_alone() {
        assert!(!is_transfer_dialog(
            &dialog_frame(&DOCUMENT_RECEIVED, 69, false),
            false
        ));
        let mut other_title = DOCUMENT_SENT;
        other_title[4] ^= 0xffff << 80;
        assert!(!is_transfer_dialog(
            &dialog_frame(&other_title, 69, true),
            false
        ));
        let mut truncated = dialog_frame(&DOCUMENT_SENT, 45, true);
        truncated.rgb565.pop();
        assert!(!is_transfer_dialog(&truncated, false));
    }
}
