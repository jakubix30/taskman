//! Tools tab: quick Windows repair & maintenance utilities (zero drivers).

use crate::app::TaskManApp;
use crate::icons::Icon;
use eframe::egui;
use tm_platform::tools::{RepairToolId, run_repair_tool};
use tm_ui::theme::{self, Palette};

struct ToolCardMeta {
    id: RepairToolId,
    title: &'static str,
    desc: &'static str,
    detail: &'static str,
    needs_admin: bool,
    confirm_msg: Option<&'static str>,
}

const TOOL_CARDS: &[ToolCardMeta] = &[
    ToolCardMeta {
        id: RepairToolId::FreeRam,
        title: "Free RAM (Empty Working Sets)",
        desc: "Trims unused working-set pages from accessible running processes to reclaim physical memory.",
        detail: "EmptyWorkingSet across accessible processes (run elevated to include system processes)",
        needs_admin: false,
        confirm_msg: None,
    },
    ToolCardMeta {
        id: RepairToolId::RestartExplorer,
        title: "Restart Windows Explorer",
        desc: "Restarts explorer.exe when the taskbar, Start menu, or desktop freezes.",
        detail: "Interactive shell restart (no admin required)",
        needs_admin: false,
        confirm_msg: None,
    },
    ToolCardMeta {
        id: RepairToolId::IconCacheLight,
        title: "Icon Cache Reset (Light)",
        desc: "Refreshes shell icon thumbnails without closing Explorer.",
        detail: "ie4uinit.exe -show",
        needs_admin: false,
        confirm_msg: None,
    },
    ToolCardMeta {
        id: RepairToolId::IconCacheHard,
        title: "Icon Cache Reset (Hard)",
        desc: "Stops Explorer, deletes IconCache.db and Explorer iconcache* files, then restarts Explorer.",
        detail: "%LocalAppData%\\IconCache.db & iconcache*",
        needs_admin: false,
        confirm_msg: Some(
            "This will close explorer.exe, delete cached icon files, and restart the shell.",
        ),
    },
    ToolCardMeta {
        id: RepairToolId::ResetSpooler,
        title: "Reset Print Spooler",
        desc: "Stops spooler, clears stuck print queue files, and starts spooler again.",
        detail: r"net stop spooler & del PRINTERS\*.* & net start spooler",
        needs_admin: true,
        confirm_msg: Some(
            "This will stop Print Spooler and delete all queued print jobs in spool\\PRINTERS.",
        ),
    },
    ToolCardMeta {
        id: RepairToolId::RestartSearch,
        title: "Restart Windows Search",
        desc: "Restarts WSearch indexing service when Start or Explorer search stops finding files.",
        detail: "net stop WSearch & net start WSearch",
        needs_admin: true,
        confirm_msg: None,
    },
    ToolCardMeta {
        id: RepairToolId::RestartFontCache,
        title: "Restart Font Cache",
        desc: "Restarts FontCache service to fix missing, garbled, or stale system fonts.",
        detail: "net stop FontCache & net start FontCache",
        needs_admin: true,
        confirm_msg: None,
    },
    ToolCardMeta {
        id: RepairToolId::RestartAudio,
        title: "Restart Audio Services",
        desc: "Restarts audiosrv and AudioEndpointBuilder to recover stuck or missing sound output.",
        detail: "audiosrv + AudioEndpointBuilder",
        needs_admin: true,
        confirm_msg: None,
    },
];

#[derive(Clone, Default)]
struct ToolsUiState {
    pending_confirm: Option<RepairToolId>,
    last_status: Option<(String, bool)>,
}

pub fn show(app: &mut TaskManApp, ui: &mut egui::Ui) {
    let pal = theme::palette(ui);

    crate::app_ui::tab_header(app, ui, &pal, |_app, _ui| {}, |_app, _ui| {});

    let state_id = ui.make_persistent_id("tools-tab-ui-state");
    let mut st: ToolsUiState = ui
        .ctx()
        .data(|d| d.get_temp::<ToolsUiState>(state_id))
        .unwrap_or_default();

    let mut trigger: Option<RepairToolId> = None;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new("Quick Windows maintenance and repair utilities.")
                        .size(12.5)
                        .color(pal.text_dim),
                );
            });

            if let Some((msg, is_err)) = &st.last_status {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.label(egui::RichText::new(msg).size(12.0).color(if *is_err {
                        pal.heat_high
                    } else {
                        pal.ok_green
                    }));
                });
            }

            ui.add_space(10.0);
            for card in TOOL_CARDS {
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    draw_tool_card(ui, &pal, card, &mut st, &mut trigger);
                    ui.add_space(16.0);
                });
                ui.add_space(8.0);
            }
            ui.add_space(16.0);
        });

    if let Some(id) = trigger {
        match run_repair_tool(id) {
            Ok(msg) => {
                app.shared.toast(msg.clone());
                st.last_status = Some((msg, false));
            }
            Err(err) => {
                app.shared.toast(err.clone());
                st.last_status = Some((err, true));
            }
        }
        st.pending_confirm = None;
    }

    ui.ctx().data_mut(|d| d.insert_temp(state_id, st));
}

fn draw_tool_card(
    ui: &mut egui::Ui,
    pal: &Palette,
    card: &ToolCardMeta,
    st: &mut ToolsUiState,
    trigger: &mut Option<RepairToolId>,
) {
    // Reserve symmetric outer padding (16 px left + 16 px right) and frame
    // inner margin (12 px * 2) so cards always fit at any DPI/window width.
    let card_w = (ui.available_width() - 32.0).max(280.0);
    let inner_w = (card_w - 24.0).max(240.0);
    egui::Frame::group(ui.style())
        .fill(pal.card_bg)
        .stroke(egui::Stroke::new(1.0, pal.stroke))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.horizontal(|ui| {
                // Reserve the action column width explicitly so long
                // descriptions wrap cleanly instead of pushing `Run` out.
                let confirming = st.pending_confirm == Some(card.id);
                let action_w = if confirming { 148.0 } else { 76.0 };
                let text_w = (ui.available_width() - action_w - 8.0).max(140.0);

                ui.allocate_ui_with_layout(
                    egui::vec2(text_w, 0.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.set_max_width(text_w);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(card.title).strong().size(13.5));
                            if card.needs_admin {
                                ui.label(
                                    egui::RichText::new("Admin")
                                        .size(10.5)
                                        .color(pal.warn_orange),
                                );
                            }
                        });
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(card.desc)
                                    .size(12.0)
                                    .color(pal.text_dim),
                            )
                            .wrap(),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(card.detail)
                                    .size(10.5)
                                    .monospace()
                                    .color(pal.text_dim.gamma_multiply(0.8)),
                            )
                            .wrap(),
                        );
                    },
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if confirming {
                        if ui.button("Cancel").clicked() {
                            st.pending_confirm = None;
                        }
                        if ui.button("Confirm").clicked() {
                            *trigger = Some(card.id);
                        }
                    } else if flat_run_button(ui, pal, card.id, Icon::Play, "Run") {
                        if card.confirm_msg.is_some() {
                            st.pending_confirm = Some(card.id);
                        } else {
                            *trigger = Some(card.id);
                        }
                    }
                });
            });

            if st.pending_confirm == Some(card.id)
                && let Some(msg) = card.confirm_msg
            {
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(egui::RichText::new(msg).size(11.5).color(pal.warn_orange))
                        .wrap(),
                );
            }
        });
}

fn flat_run_button(
    ui: &mut egui::Ui,
    pal: &Palette,
    id: RepairToolId,
    icon: Icon,
    label: &str,
) -> bool {
    let egui_id = ui.make_persistent_id(("tool-run-btn", id as u8));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(68.0, 28.0), egui::Sense::hover());
    let resp = ui.interact(rect, egui_id, egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(4), pal.card_bg_hover);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            6.0,
            egui::Stroke::new(1.5, pal.accent),
            egui::StrokeKind::Outside,
        );
    }
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        egui::vec2(14.0, 14.0),
    );
    crate::icons::draw(ui, icon, icon_rect, pal.text);
    ui.painter().text(
        egui::pos2(rect.left() + 26.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.0),
        pal.text,
    );
    resp.clicked()
}
