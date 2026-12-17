use eframe::egui::Color32;
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
pub enum CanvasTheme {
    #[default]
    Porcelain,
    Midnight,
}

pub struct Palette {
    pub sheet: Color32,
    pub body: Color32,
    pub wire: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub trace: Color32,
    pub group: Color32,
    pub dots: Color32,
    pub grid: Color32,
    pub major: Color32,
    pub frame: Color32,
    pub ruling: Color32,
    pub boundary: (Color32, Color32),
    pub logic_group: (Color32, Color32),
    pub auxiliary: (Color32, Color32),
    pub hsr: (Color32, Color32),
    pub module: (Color32, Color32),
    pub combi: (Color32, Color32),
    pub seq: (Color32, Color32),
}
const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
impl CanvasTheme {
    pub fn palette(self) -> Palette {
        match self {
            Self::Porcelain => Palette {
                sheet: rgb(0xf5f6f3),
                body: Color32::WHITE,
                wire: rgb(0x516479),
                text: rgb(0x243344),
                muted: rgb(0x666c79),
                trace: rgb(0xae500d),
                group: rgb(0x337982),
                dots: rgb(0xcfcfcf),
                grid: rgb(0xedebe2),
                major: rgb(0xdcddd4),
                frame: rgb(0xbebebe),
                ruling: rgb(0x95968a),
                boundary: (rgb(0x00667b), rgb(0xceeff4)),
                logic_group: (rgb(0x45499a), rgb(0xe0e3fa)),
                auxiliary: (rgb(0x805510), rgb(0xf8e9bd)),
                hsr: (rgb(0x89365c), rgb(0xf8e0ea)),
                module: (rgb(0x365b80), rgb(0xeaf0f5)),
                combi: (rgb(0x24695f), rgb(0xe7f2ef)),
                seq: (rgb(0x674b83), rgb(0xf0ebf5)),
            },
            Self::Midnight => Palette {
                sheet: rgb(0x202733),
                body: rgb(0x2c3543),
                wire: rgb(0xadbccd),
                text: rgb(0xe8eef6),
                muted: rgb(0xafbac9),
                trace: rgb(0xffb36f),
                group: rgb(0x8ac9dc),
                dots: rgb(0x46515f),
                grid: rgb(0x2b3541),
                major: rgb(0x374453),
                frame: rgb(0x505e70),
                ruling: rgb(0x5b6878),
                boundary: (rgb(0x80ddeb), rgb(0x214650)),
                logic_group: (rgb(0xb9bdff), rgb(0x37395b)),
                auxiliary: (rgb(0xf0cb80), rgb(0x4c4028)),
                hsr: (rgb(0xf3adcb), rgb(0x513445)),
                module: (rgb(0x9fc6ee), rgb(0x344658)),
                combi: (rgb(0x87d8c4), rgb(0x2c4847)),
                seq: (rgb(0xc9b0e9), rgb(0x443d55)),
            },
        }
    }
    pub fn settings_path() -> Option<PathBuf> {
        env::var_os("LOCALAPPDATA").map(|dir| {
            PathBuf::from(dir)
                .join("BeyondRTL")
                .join("canvas-theme.json")
        })
    }
    pub fn load(path: &Path) -> Self {
        crate::app_paths::read_setting(path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }
    pub fn save(self, path: &Path) -> io::Result<()> {
        let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut tmp, &self)?;
        tmp.flush()?;
        tmp.persist(path)?;
        Ok(())
    }
}
