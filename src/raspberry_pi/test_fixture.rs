//! The Pi as `boards/rpi3/board.bsx` declares it, its pins but for their form.
use crate::prelude::*;
use beet::prelude::*;

pub const SHA256: &str =
	"e8b59fe10a4daa3cd2b127479f40b9856cfe3677154e8f24ae2aa70e3bb7c8eb";

pub fn board() -> Board {
	Board {
		name: "rpi3".into(),
		platform: Platform::LinuxArm64,
		boot: BootMethod::RpiNetboot,
		ram_mib: 1024,
		console: "ttyS1".into(),
		data_source: Some("tmpfs".into()),
		device_tree: Some("bcm2837-rpi-3-b.dtb".into()),
	}
}

pub fn server() -> NetbootServer {
	NetbootServer {
		tftp_root: "/srv/tftp/rpi3".into(),
		address: "10.53.14.1".into(),
		board_address: "10.53.14.2".into(),
		largest_file: Some(54_062_772),
	}
}

/// The source of `role`, the file `name` pinned at a commit.
pub fn source(role: SourceRole, name: &str) -> ImageSource {
	ImageSource {
		role,
		url: format!("https://example.org/firmware/12eeaa1/boot/{name}").into(),
		rev: "12eeaa1".into(),
		sha256: Some(SHA256.into()),
		license: "LicenseRef-test".into(),
	}
}

pub fn manifest() -> BoardManifest {
	BoardManifest::new(
		board(),
		Userspace {
			libc: "glibc".into(),
			init: "systemd".into(),
		},
		vec![],
		vec![
			source(SourceRole::Userspace, "buildroot.tar.xz"),
			source(SourceRole::Kernel, "linux.tar.xz"),
			source(SourceRole::Bootcode, "bootcode.bin"),
			source(SourceRole::GpuFirmware, "start.elf"),
			source(SourceRole::GpuFixup, "fixup.dat"),
		],
	)
	.unwrap()
}

/// The text of `path` in this repository, ie `boards/rpi3/config.txt`.
pub fn read(path: &str) -> String {
	fs_ext::read_to_string(AbsPath::workspace_root().join(path)).unwrap()
}
