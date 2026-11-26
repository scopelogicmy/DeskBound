use bevy_egui::egui;

pub(crate) const CONTROL_HEIGHT: f32 = 40.;

pub(crate) const INK: egui::Color32 = egui::Color32::from_rgb(227, 226, 233);
pub(crate) const MUTED: egui::Color32 = egui::Color32::from_rgb(199, 204, 212);
pub(crate) const PANEL: egui::Color32 = egui::Color32::from_rgb(29, 41, 52);
pub(crate) const CANVAS: egui::Color32 = egui::Color32::from_rgb(23, 35, 45);
pub(crate) const SURFACE: egui::Color32 = egui::Color32::from_rgb(32, 45, 57);
pub(crate) const BORDER: egui::Color32 = egui::Color32::from_rgb(58, 72, 84);
pub(crate) const ACCENT: egui::Color32 = egui::Color32::from_rgb(92, 210, 235);
#[allow(dead_code)]
pub(crate) const USER_BUBBLE: egui::Color32 = egui::Color32::from_rgb(53, 86, 109);
pub(crate) const SUCCESS: egui::Color32 = egui::Color32::from_rgb(117, 204, 157);
pub(crate) const WARNING: egui::Color32 = egui::Color32::from_rgb(242, 190, 103);
pub(crate) const DANGER: egui::Color32 = egui::Color32::from_rgb(245, 124, 119);

pub(crate) fn apply(context: &egui::Context) {
    let mut style = (*context.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.override_text_color = Some(INK);
    style.visuals.panel_fill = PANEL;
    style.visuals.window_fill = PANEL;
    style.visuals.extreme_bg_color = CANVAS;
    style.visuals.faint_bg_color = egui::Color32::from_rgb(26, 38, 49);
    style.visuals.code_bg_color = egui::Color32::from_rgb(20, 31, 41);
    style.visuals.window_stroke = egui::Stroke::new(1.0, BORDER);
    style.visuals.window_corner_radius = egui::CornerRadius::same(12);
    style.visuals.menu_corner_radius = egui::CornerRadius::same(10);
    style.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.2);
    style.visuals.selection.stroke = egui::Stroke::new(1.0, ACCENT);
    style.visuals.hyperlink_color = ACCENT;
    style.visuals.warn_fg_color = WARNING;
    style.visuals.error_fg_color = DANGER;
    for widget in [
        &mut style.visuals.widgets.noninteractive,
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::same(8);
    }
    style.visuals.widgets.noninteractive.bg_fill = PANEL;
    style.visuals.widgets.noninteractive.weak_bg_fill = PANEL;
    style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, BORDER);
    style.visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, MUTED);
    style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(35, 49, 61);
    style.visuals.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(31, 44, 56);
    style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, BORDER);
    style.visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, INK);
    style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(41, 58, 72);
    style.visuals.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(37, 53, 67);
    style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(2.0, ACCENT);
    style.visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, INK);
    style.visuals.widgets.active.bg_fill = egui::Color32::from_rgb(47, 68, 84);
    style.visuals.widgets.active.weak_bg_fill = egui::Color32::from_rgb(40, 60, 75);
    style.visuals.widgets.active.bg_stroke = egui::Stroke::new(2.0, ACCENT);
    style.visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, INK);
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(16.0, 10.0);
    style.spacing.interact_size.y = CONTROL_HEIGHT;
    style.spacing.menu_margin = egui::Margin::same(8);
    style.spacing.window_margin = egui::Margin::same(16);
    style.spacing.text_edit_width = f32::INFINITY;
    style.spacing.indent = 16.0;
    style
        .text_styles
        .insert(egui::TextStyle::Heading, egui::FontId::proportional(24.0));
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(16.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(16.0));
    style
        .text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(14.0));
    context.set_style(style);
}

pub(crate) fn panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL)
        .inner_margin(egui::Margin::same(16))
        .stroke(egui::Stroke::new(1., BORDER))
}

pub(crate) fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE)
        .inner_margin(egui::Margin::same(16))
        .corner_radius(10)
}

pub(crate) fn status(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(8., 8.), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 3., color);
        ui.label(egui::RichText::new(text).small().color(INK));
    });
}

pub(crate) fn text_field(ui: &mut egui::Ui, text: &mut String) -> egui::Response {
    let vertical_padding =
        ((CONTROL_HEIGHT - ui.text_style_height(&egui::TextStyle::Body)) / 2.).max(0.) as i8;
    ui.add(
        egui::TextEdit::singleline(text)
            .font(egui::TextStyle::Body)
            .desired_width(ui.spacing().text_edit_width.min(ui.available_width()))
            .margin(egui::Margin::symmetric(16, vertical_padding))
            .min_size(egui::vec2(0., CONTROL_HEIGHT)),
    )
}

pub(crate) fn text_area(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::multiline(text)
        .font(egui::TextStyle::Body)
        .margin(egui::Margin::symmetric(16, 10))
        .desired_width(f32::INFINITY)
}

pub(crate) fn reserve_field_action(ui: &mut egui::Ui, label: &str) {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text_width = ui.fonts(|fonts| fonts.layout_no_wrap(label.to_owned(), font, INK).size().x);
    ui.spacing_mut().text_edit_width = (ui.available_width()
        - text_width
        - ui.spacing().button_padding.x * 2.
        - 32.
        - ui.spacing().item_spacing.x)
        .max(40.);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_and_action_fit_their_row_at_supported_scales() {
        for scale in [1., 1.25, 1.5] {
            let context = egui::Context::default();
            apply(&context);
            context.set_zoom_factor(scale);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600., 300.),
                )),
                ..Default::default()
            };
            let mut project = "a long project path".repeat(10);
            let _ = context.run(input, |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    ui.horizontal(|ui| {
                        let right_edge = ui.max_rect().right();
                        reserve_field_action(ui, "Browse…");
                        let field = text_field(ui, &mut project);
                        let button = ui.button("Browse…");
                        assert!(button.rect.right() <= right_edge + 1.);
                        assert!(
                            (field.interact_rect.height() - button.rect.height()).abs() <= 1.,
                            "scale {scale}: field {}, button {}",
                            field.interact_rect.height(),
                            button.rect.height()
                        );
                    });
                });
            });
        }
    }

    #[test]
    fn body_and_muted_text_meet_contrast_target_on_surfaces() {
        for background in [CANVAS, PANEL, SURFACE, USER_BUBBLE] {
            assert!(contrast_ratio(INK, background) >= 4.5);
        }
        for background in [CANVAS, PANEL, SURFACE, USER_BUBBLE] {
            assert!(contrast_ratio(MUTED, background) >= 4.5);
        }
    }

    fn contrast_ratio(foreground: egui::Color32, background: egui::Color32) -> f32 {
        let foreground_luminance = relative_luminance(foreground);
        let background_luminance = relative_luminance(background);
        (foreground_luminance.max(background_luminance) + 0.05)
            / (foreground_luminance.min(background_luminance) + 0.05)
    }

    fn relative_luminance(color: egui::Color32) -> f32 {
        let channel = |value: u8| {
            let value = f32::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
    }
}
