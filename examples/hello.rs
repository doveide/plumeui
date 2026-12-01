//! Smoke test for the winit shell: a label and an icon button on the app
//! background. Idle CPU/GPU usage should be ~0%.

use plumeui::app::{run, App, AppConfig};
use plumeui::ui::Ui;
use plumeui::{Assets, Color, IconId};

#[derive(Default)]
struct Hello {
    star: Option<IconId>,
    clicks: u32,
}

impl App for Hello {
    fn init(&mut self, assets: &mut Assets) {
        self.star = assets.icons.get("star");
    }

    fn ui(&mut self, ui: &mut Ui) {
        let rect = ui.screen_rect().expand(-24.0);
        ui.child(rect, |ui| {
            ui.heading("Hello, plume");
            ui.label_muted("Event-driven: nothing is redrawn while you don't interact.");
            if let Some(star) = self.star {
                if ui.button_icon(star, "Star").clicked {
                    self.clicks += 1;
                }
            }
            if self.clicks > 0 {
                ui.label(if self.clicks == 1 { "Starred once." } else { "Starred again." });
            }
        });
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    run(
        AppConfig { title: "plume hello".into(), size: (960.0, 640.0), clear_color: Color::hex(0x1b1918), ..AppConfig::default() },
        Hello::default(),
    )
}
