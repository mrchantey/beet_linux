//! MAC addresses in text, which name a device and so never leave this machine.

/// The length of a MAC address as text.
pub const LEN: usize = 17;

/// Whether `text` is six colon separated hex octets, ie `b8:27:eb:00:00:00`.
pub fn is_mac(text: &str) -> bool {
	text.len() == LEN
		&& text.bytes().enumerate().all(|(i, byte)| match i % 3 {
			2 => byte == b':',
			_ => byte.is_ascii_hexdigit(),
		})
}

#[cfg(test)]
mod test {
	use super::*;
	use beet::prelude::*;

	#[beet::test]
	fn is_six_octets() {
		is_mac("b8:27:EB:00:00:0f").xpect_true();
		for text in [
			"",
			"b8:27:eb:00:00",
			"b8:27:eb:00:00:0g",
			"b8-27-eb-00-00-00",
			"b8:27:eb:00:00:00:00",
		] {
			is_mac(text).xpect_false();
		}
	}
}
