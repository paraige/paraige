//! Wizard (5 steps) over the same state as the editor: file, columns, rules, filters,
//! preview and save.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    Context, Div, FontWeight, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::editor::CsvFormatPage;
use crate::i18n::tr;
use crate::ui::layout;

pub const STEPS: [&str; 5] = [
    "csv_format.step.file",
    "csv_format.step.columns",
    "csv_format.step.rules",
    "csv_format.step.filters",
    "csv_format.step.save",
];

impl CsvFormatPage {
    /// Whether "Suivant" is allowed from the current step.
    fn can_go_on(&self) -> bool {
        self.can_leave(self.step.unwrap_or(1))
    }

    /// Whether `step` is complete enough to go past it.
    fn can_leave(&self, step: usize) -> bool {
        match step {
            1 => self.sample.is_some(),
            2 => self.role_error.is_none(),
            _ => true,
        }
    }

    /// A step can be reached by clicking its pill: any earlier one, a later one when every
    /// step before it is complete.
    fn can_reach(&self, target: usize) -> bool {
        let current = self.step.unwrap_or(1);
        target <= current || (current..target).all(|step| self.can_leave(step))
    }

    fn step_bar(&self, cx: &mut Context<Self>) -> Div {
        let current = self.step.unwrap_or(1);
        let mut bar = h_flex().gap_2().items_center();
        for (index, key) in STEPS.iter().enumerate() {
            let number = index + 1;
            let (bg, fg) = if number == current {
                (cx.theme().primary, cx.theme().primary_foreground)
            } else if number < current {
                (cx.theme().success.opacity(0.2), cx.theme().foreground)
            } else {
                (cx.theme().muted, cx.theme().muted_foreground)
            };
            if index > 0 {
                bar = bar.child(div().w(px(24.)).h(px(1.)).bg(cx.theme().border));
            }
            let reachable = number != current && self.can_reach(number);
            let hover = cx.theme().primary.opacity(0.25);
            let mut pill = h_flex()
                .id(("wizard-step", number))
                .gap_2()
                .items_center()
                .px_3()
                .py_1()
                .rounded_full()
                .bg(bg)
                .text_color(fg)
                .text_sm()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(number.to_string()),
                )
                .child(tr(key));
            if reachable {
                pill = pill
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.can_reach(number) {
                            this.step = Some(number);
                            cx.notify();
                        }
                    }));
            }
            bar = bar.child(pill);
        }
        bar
    }

    fn step_buttons(&self, cx: &mut Context<Self>) -> Div {
        let step = self.step.unwrap_or(1);
        let previous = Button::new("wizard-previous")
            .label(tr("csv_format.previous"))
            .icon(IconName::ArrowLeft)
            .small()
            .disabled(step == 1)
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(step) = this.step.as_mut() {
                    *step = (*step - 1).max(1);
                }
                cx.notify();
            }));
        let mut row = h_flex().gap_2().justify_between().child(previous);
        if step < STEPS.len() {
            let mut right = h_flex().gap_2();
            if step == 4 {
                right = right.child(
                    Button::new("wizard-skip")
                        .label(tr("csv_format.skip"))
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.step = Some(5);
                            cx.notify();
                        })),
                );
            }
            right = right.child(
                Button::new("wizard-next")
                    .label(tr("csv_format.next"))
                    .icon(IconName::ArrowRight)
                    .primary()
                    .small()
                    .disabled(!self.can_go_on())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.can_go_on()
                            && let Some(step) = this.step.as_mut()
                        {
                            *step += 1;
                        }
                        cx.notify();
                    })),
            );
            row = row.child(right);
        } else {
            row = row.child(
                Button::new("wizard-save")
                    .label(tr("common.save"))
                    .icon(IconName::Check)
                    .primary()
                    .small()
                    .disabled(!self.can_save(cx))
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            );
        }
        row
    }

    pub(super) fn render_wizard(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let step = self.step.unwrap_or(1);
        let raw_card = |page: &Self, cx: &mut Context<Self>| {
            let body = v_flex()
                .gap_3()
                .child(page.sample_bar(cx))
                .children(page.raw_table(cx));
            layout::card(cx, Some(tr("csv_format.raw_preview")), body)
        };
        let body = match step {
            1 => v_flex()
                .gap_4()
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("csv_format.wizard_file_help")),
                )
                .child(raw_card(self, cx))
                .children(self.sample.is_some().then(|| self.section_csv(cx))),
            2 => v_flex()
                .gap_4()
                .child(self.section_roles(cx))
                .child(raw_card(self, cx)),
            3 => v_flex()
                .gap_4()
                .child(self.section_dates(cx))
                .child(self.section_amounts(cx))
                .child(self.section_label(cx))
                .child(self.preview_card(cx)),
            4 => v_flex()
                .gap_4()
                .child(self.section_filters(cx))
                .child(self.section_transforms(cx))
                .child(self.preview_card(cx)),
            _ => v_flex()
                .gap_4()
                .child(self.section_identification(cx))
                .child(self.section_detection(cx))
                .child(self.preview_card(cx)),
        };
        v_flex()
            .gap_4()
            .child(self.step_bar(cx))
            .child(body)
            .child(self.step_buttons(cx))
    }

    fn preview_card(&self, cx: &mut Context<Self>) -> Div {
        layout::card(cx, Some(tr("csv_format.preview")), self.analysed(cx))
    }
}
