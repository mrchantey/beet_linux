use crate::prelude::*;
use beet::prelude::*;

/// The TV's kiosk: a packaged Tizen web app showing one page full screen,
/// its pins authored once in `tizen/kiosk/kiosk.bsx` around the `kiosk-*`
/// verbs, which resolve it by ancestry.
///
/// ```bsx
/// <TizenKiosk package="BeetKiosk1" app="Kiosk" name="Kiosk" version="1.0.0" required_version="7.0" privileges=["http://tizen.org/privilege/internet"] author="TIZEN_AUTHOR" distributor="TIZEN_DISTRIBUTOR">
/// 	<slot/>
/// </TizenKiosk>
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct TizenKiosk {
	/// The package id, ten letters and digits, which the TV knows an update
	/// by.
	pub package: SmolStr,
	/// The app's name within the package, letters and digits.
	pub app: SmolStr,
	/// The name the TV shows.
	pub name: SmolStr,
	/// The version, three numbers, ie `1.0.0`. The TV installs a higher one
	/// over the last.
	pub version: SmolStr,
	/// The oldest Tizen it runs on, ie `7.0`.
	pub required_version: SmolStr,
	/// The privileges it asks for, each a url, all of the public level.
	pub privileges: Vec<SmolStr>,
	/// The secrets record holding its author's [`TizenSigner`] bundle.
	pub author: SmolStr,
	/// The secrets record holding its distributor's [`TizenSigner`] bundle.
	pub distributor: SmolStr,
}

impl TizenKiosk {
	/// Where a build leaves the signed package, relative to the working
	/// directory.
	pub const WGT: &'static str = "out/tizen/kiosk.wgt";
	/// Its manifest, each pin a `{{placeholder}}`.
	const CONFIG: &'static str = include_str!("../../tizen/kiosk/config.xml");
	/// Its other files, taken as they are.
	const FILES: [(&'static str, &'static [u8]); 3] = [
		("icon.png", include_bytes!("../../tizen/kiosk/icon.png")),
		("index.html", include_bytes!("../../tizen/kiosk/index.html")),
		("shell.js", include_bytes!("../../tizen/kiosk/shell.js")),
	];

	/// The nearest declaration at or above `entity`.
	pub async fn of(entity: &AsyncEntity) -> Result<Self> {
		entity
			.with_state::<AncestorQuery<&Self>, _>(|entity, kiosks| {
				kiosks.get(entity).cloned()
			})
			.await?
	}

	/// Bring it to the front of `tv`, opening it where it is closed, on the
	/// page it last showed.
	pub async fn open(&self, tv: &TizenTv) -> Result {
		self.start(&mut tv.sdb().await?).await
	}

	/// Show `url` on `tv`, the page it then reopens.
	///
	/// No launch the TV takes from the LAN carries a url to an app, so it is
	/// left in a file the shell reads as it starts, the kiosk closed first.
	pub async fn show(&self, tv: &TizenTv, url: &str) -> Result {
		if !(url.starts_with("http://") || url.starts_with("https://")) {
			bevybail!("the kiosk shows an http or https url, not `{url}`");
		}
		let mut sdb = tv.sdb().await?;
		let file =
			format!("{}/{}.url", sdb.tools_folder().await?, self.package);
		sdb.push(&file, url.as_bytes(), 0).await?;
		sdb.app_command(&format!("0 kill {}", self.package)).await?;
		self.start(&mut sdb).await
	}

	async fn start<S: ByteStream>(&self, sdb: &mut SdbClient<S>) -> Result {
		let out = sdb
			.app_command(&format!("0 was_execute {}", self.application()))
			.await?;
		// `resumed` where it was running, behind another app or not
		if !out.contains("launched") && !out.contains("resumed") {
			bevybail!("the TV did not open the kiosk:\n{}", out.trim());
		}
		Ok(())
	}

	/// The app's id, ie `BeetKiosk1.Kiosk`.
	pub fn application(&self) -> String {
		format!("{}.{}", self.package, self.app)
	}

	/// The unsigned package, refusing a pin the TV would refuse or that is
	/// more than a word of its manifest.
	pub fn package(&self) -> Result<TizenPackage> {
		self.validate()?;
		let privileges = self
			.privileges
			.iter()
			.map(|name| format!("\t<tizen:privilege name=\"{name}\"/>"))
			.collect::<Vec<_>>()
			.join("\n");
		let config = [
			("application", self.application().as_str()),
			("package", &self.package),
			("name", &self.name),
			("version", &self.version),
			("required_version", &self.required_version),
			("privileges", &privileges),
		]
		.into_iter()
		.fold(Self::CONFIG.to_string(), |config, (key, value)| {
			config.replace(&format!("{{{{{key}}}}}"), value)
		});
		Self::FILES
			.into_iter()
			.fold(
				TizenPackage::default().with_file("config.xml", config),
				|package, (path, data)| package.with_file(path, data),
			)
			.xok()
	}

	fn validate(&self) -> Result {
		let word = |text: &str| {
			!text.is_empty()
				&& text.chars().all(|ch| ch.is_ascii_alphanumeric())
		};
		if self.package.len() != 10 || !word(&self.package) {
			bevybail!(
				"the package id `{}` is not ten letters and digits",
				self.package
			);
		}
		if !word(&self.app) {
			bevybail!("the app `{}` is not letters and digits", self.app);
		}
		let numbers = |text: &str, count: usize| {
			text.split('.').count() == count
				&& text.split('.').all(|part| part.parse::<u16>().is_ok())
		};
		if !numbers(&self.version, 3) {
			bevybail!("the version `{}` is not three numbers", self.version);
		}
		if !numbers(&self.required_version, 2) {
			bevybail!(
				"the required version `{}` is not two numbers",
				self.required_version
			);
		}
		for text in self.privileges.iter().chain([&self.name]) {
			if text.is_empty() || text.contains(['<', '>', '&', '"', '{']) {
				bevybail!("`{text}` does not belong in a manifest");
			}
		}
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn kiosk() -> TizenKiosk {
		TizenKiosk {
			package: "TestKiosk1".into(),
			app: "Kiosk".into(),
			name: "Kiosk".into(),
			version: "1.0.0".into(),
			required_version: "7.0".into(),
			privileges: vec![
				"http://tizen.org/privilege/internet".into(),
				"http://tizen.org/privilege/tv.inputdevice".into(),
			],
			author: "TIZEN_AUTHOR".into(),
			distributor: "TIZEN_DISTRIBUTOR".into(),
		}
	}

	#[beet::test]
	fn fills_every_pin() {
		let package = kiosk().package().unwrap();
		core::str::from_utf8(package.file("config.xml").unwrap())
			.unwrap()
			.xpect_contains(
				"id=\"TestKiosk1.Kiosk\" package=\"TestKiosk1\" required_version=\"7.0\"",
			)
			.xpect_contains("version=\"1.0.0\" viewmodes")
			.xpect_contains(
				"<tizen:privilege name=\"http://tizen.org/privilege/tv.inputdevice\"/>",
			)
			.xnot()
			.xpect_contains("{{");
		package.file("shell.js").xpect_some();
	}

	#[beet::test]
	fn refuses_a_malformed_pin() {
		let refusal = |change: fn(&mut TizenKiosk)| {
			let mut kiosk = kiosk();
			change(&mut kiosk);
			kiosk.package().unwrap_err().to_string()
		};
		refusal(|kiosk| kiosk.package = "short".into())
			.xpect_contains("ten letters");
		refusal(|kiosk| kiosk.version = "1.0".into())
			.xpect_contains("three numbers");
		refusal(|kiosk| kiosk.name = "<b>".into())
			.xpect_contains("does not belong");
	}
}
