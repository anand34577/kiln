use std::time::{Duration, Instant};

use egui::{Align2, CornerRadius, Frame, Label, Margin, RichText, Stroke};

use crate::{
    components::icon_button,
    icons::{self, Icon},
    theme::{
        semibold, Palette, RADIUS_SM, SPACE_MD, SPACE_SM, STATUS_HEIGHT, TEXT_BODY, TEXT_SMALL,
    },
};

const MAX_TOASTS: usize = 3;
const TOAST_LIFETIME: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Tone {
    Info,
    Success,
    Warning,
}

#[derive(Clone, Debug)]
struct Toast {
    id: u64,
    title: &'static str,
    message: String,
    tone: Tone,
    expires: Instant,
}

#[derive(Debug)]
pub(crate) enum TargetEvent {
    DeviceConnected(String),
    DeviceDisconnected(String),
    DeviceReconnected(String),
    MonitorConnected(String),
    MonitorDisconnected(String),
    SecondBoardDisconnected(String),
}

impl TargetEvent {
    fn parts(self) -> (&'static str, String, Tone) {
        match self {
            Self::DeviceConnected(port) => (
                "Device connected",
                format!("{port} is ready to use."),
                Tone::Success,
            ),
            Self::DeviceDisconnected(port) => (
                "Device disconnected",
                format!(
                    "The selected device is no longer available on {port}. Kiln will keep watching for it."
                ),
                Tone::Warning,
            ),
            Self::DeviceReconnected(port) => (
                "Device reconnected",
                format!("Serial monitor is open on {port} again."),
                Tone::Success,
            ),
            Self::MonitorConnected(port) => (
                "Monitor connected",
                format!("Serial monitor is open on {port}."),
                Tone::Success,
            ),
            Self::MonitorDisconnected(port) => (
                "Monitor disconnected",
                format!("Serial monitor closed on {port}. The board is still plugged in."),
                Tone::Info,
            ),
            Self::SecondBoardDisconnected(port) => (
                "Second board disconnected",
                format!("Second board on {port} is offline."),
                Tone::Warning,
            ),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Toasts {
    next_id: u64,
    items: Vec<Toast>,
}

impl Toasts {
    pub(crate) fn push(&mut self, event: TargetEvent) {
        self.next_id += 1;
        let (title, message, tone) = event.parts();
        if self.items.len() == MAX_TOASTS {
            self.items.remove(0);
        }
        self.items.push(Toast {
            id: self.next_id,
            title,
            message,
            tone,
            expires: Instant::now() + TOAST_LIFETIME,
        });
    }

    fn retain_active(&mut self, now: Instant) {
        self.items.retain(|toast| toast.expires > now);
    }

    pub(crate) fn show(&mut self, context: &egui::Context, colors: &Palette) {
        let now = Instant::now();
        self.retain_active(now);
        let Some(next_expiry) = self.items.iter().map(|toast| toast.expires).min() else {
            return;
        };
        context.request_repaint_after(next_expiry.saturating_duration_since(now));

        let items = self.items.clone();
        let width = (context.content_rect().width() - 2.0 * SPACE_MD).clamp(240.0, 360.0);
        let mut dismiss = None;
        egui::Area::new(egui::Id::unique("target-device-toasts"))
            .order(egui::Order::Tooltip)
            .anchor(
                Align2::RIGHT_BOTTOM,
                egui::vec2(-SPACE_MD, -(STATUS_HEIGHT + SPACE_MD)),
            )
            .movable(false)
            .accessible_name("Target device notifications")
            .role(egui::accesskit::Role::Status)
            .show(context, |ui| {
                ui.spacing_mut().item_spacing.y = SPACE_SM;
                for toast in items {
                    let (tone, icon) = match toast.tone {
                        Tone::Info => (colors.secondary, Icon::Serial),
                        Tone::Success => (colors.success, Icon::Check),
                        Tone::Warning => (colors.warning, Icon::Warning),
                    };
                    Frame::new()
                        .fill(colors.overlay)
                        .stroke(Stroke::new(1.0, tone))
                        .corner_radius(CornerRadius::same(RADIUS_SM))
                        .inner_margin(Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8))
                        .show(ui, |ui| {
                            ui.set_width(width);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = SPACE_SM;
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(18.0, 18.0),
                                    egui::Sense::hover(),
                                );
                                icons::paint_centered(
                                    ui.painter(),
                                    icon,
                                    rect.center(),
                                    18.0,
                                    tone,
                                );
                                ui.vertical(|ui| {
                                    ui.set_width(width - 76.0);
                                    ui.label(
                                        RichText::new(toast.title)
                                            .font(semibold(TEXT_BODY))
                                            .color(colors.text),
                                    );
                                    ui.add(
                                        Label::new(
                                            RichText::new(&toast.message)
                                                .size(TEXT_SMALL)
                                                .color(colors.text),
                                        )
                                        .wrap(),
                                    );
                                });
                                if icon_button(ui, Icon::Close, false, "Dismiss notification")
                                    .clicked()
                                {
                                    dismiss = Some(toast.id);
                                }
                            });
                        });
                }
            });
        if let Some(id) = dismiss {
            self.items.retain(|toast| toast.id != id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_and_monitor_wording_stay_distinct() {
        let device = TargetEvent::DeviceDisconnected("COM20".into()).parts();
        let monitor = TargetEvent::MonitorDisconnected("COM20".into()).parts();
        assert_eq!(device.0, "Device disconnected");
        assert_eq!(monitor.0, "Monitor disconnected");
        assert!(monitor.1.contains("still plugged in"));
    }

    #[test]
    fn stack_is_bounded_and_old_toasts_expire() {
        let mut toasts = Toasts::default();
        for _ in 0..4 {
            toasts.push(TargetEvent::DeviceConnected("COM20".into()));
        }
        assert_eq!(toasts.items.len(), MAX_TOASTS);
        assert_eq!(toasts.items[0].id, 2);
        toasts.items[0].expires = Instant::now() - Duration::from_secs(1);
        toasts.retain_active(Instant::now());
        assert_eq!(toasts.items.len(), MAX_TOASTS - 1);
    }
}
