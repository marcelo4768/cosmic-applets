mod wayland_handler;
mod wayland_subscription;

use cctk::{
    sctk::{output::OutputInfo, reexports::calloop},
    toplevel_info::ToplevelInfo,
    wayland_client::protocol::wl_output::WlOutput,
    wayland_protocols::ext::{
        foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
        workspace::v1::client::ext_workspace_handle_v1::ExtWorkspaceHandleV1,
    },
};
use cosmic::{
    Element, Task, app,
    iced::{
        Alignment, Length, Subscription,
        mouse::ScrollDelta,
        widget::{container, mouse_area, row},
    },
    widget::icon,
};
use std::{
    collections::HashMap,
    process::Command,
    time::{Duration, Instant},
};
use wayland_subscription::{
    OutputUpdate, ToplevelRequest, ToplevelUpdate, WaylandRequest, WaylandUpdate,
    wayland_subscription,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GestureMode {
    MinimizeAll,
    Volume,
}

#[derive(Debug, Clone)]
enum Message {
    ToggleMode,
    ResetScrollAccum,
    Scrolled(ScrollDelta),
    Wayland(WaylandUpdate),
}

struct GestureSpacer {
    core: cosmic::app::Core,
    mode: GestureMode,
    wayland_sender: Option<calloop::channel::Sender<WaylandRequest>>,
    toplevels: HashMap<ExtForeignToplevelHandleV1, ToplevelInfo>,
    active_workspaces: Vec<ExtWorkspaceHandleV1>,
    outputs: HashMap<WlOutput, OutputInfo>,
    last_gesture_at: Option<Instant>,
    volume_scroll_accum: f32,
}

impl GestureSpacer {
    fn is_visible_here(&self, info: &ToplevelInfo) -> bool {
        let on_active_ws = self.active_workspaces.is_empty()
            || info
                .workspace
                .iter()
                .any(|ws| self.active_workspaces.contains(ws));
        let name = &self.core.applet.output_name;
        let on_output = if !name.is_empty() {
            info.output.iter().any(|out| {
                self.outputs
                    .get(out)
                    .and_then(|o| o.name.as_ref())
                    .is_some_and(|n| n == name)
            })
        } else {
            true
        };
        on_active_ws && on_output
    }
}

impl cosmic::Application for GestureSpacer {
    type Executor = cosmic::executor::Default;
    type Flags = ();
    type Message = Message;

    const APP_ID: &str = "com.custom.CosmicAppletGestureSpacer";

    fn core(&self) -> &cosmic::app::Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut cosmic::app::Core {
        &mut self.core
    }

    fn init(core: cosmic::app::Core, _flags: Self::Flags) -> (Self, app::Task<Self::Message>) {
        (
            Self {
                core,
                mode: GestureMode::MinimizeAll,
                wayland_sender: None,
                toplevels: HashMap::new(),
                active_workspaces: Vec::new(),
                outputs: HashMap::new(),
                last_gesture_at: None,
                volume_scroll_accum: 0.0,
            },
            Task::none(),
        )
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        wayland_subscription().map(Message::Wayland)
    }

    fn update(&mut self, message: Self::Message) -> app::Task<Self::Message> {
        match message {
            Message::ToggleMode => {
                self.mode = match self.mode {
                    GestureMode::MinimizeAll => GestureMode::Volume,
                    GestureMode::Volume => GestureMode::MinimizeAll,
                };
                self.volume_scroll_accum = 0.0;
            }
            Message::ResetScrollAccum => {
                self.volume_scroll_accum = 0.0;
            }
            Message::Scrolled(delta) => {
                let y = match delta {
                    ScrollDelta::Lines { y, .. } => y * 20.0,
                    ScrollDelta::Pixels { y, .. } => y,
                };

                match self.mode {
                    GestureMode::MinimizeAll => {
                        if y.abs() < 12.0 {
                            return Task::none();
                        }

                        let now = Instant::now();
                        let cooldown = Duration::from_millis(400);
                        if let Some(last) = self.last_gesture_at
                            && now.duration_since(last) < cooldown
                        {
                            return Task::none();
                        }
                        self.last_gesture_at = Some(now);

                        if let Some(tx) = self.wayland_sender.as_ref() {
                            for (handle, info) in &self.toplevels {
                                if self.is_visible_here(info) {
                                    let req = if y < 0.0 {
                                        ToplevelRequest::Minimize(handle.clone())
                                    } else {
                                        ToplevelRequest::Activate(handle.clone())
                                    };
                                    let _ = tx.send(WaylandRequest::Toplevel(req));
                                }
                            }
                        }
                    }
                    GestureMode::Volume => {
                        self.volume_scroll_accum += y;
                        while self.volume_scroll_accum >= 10.0 {
                            let _ = Command::new("wpctl")
                                .args([
                                    "set-volume",
                                    "-l",
                                    "1.0",
                                    "@DEFAULT_AUDIO_SINK@",
                                    "2%+",
                                ])
                                .spawn();
                            self.volume_scroll_accum -= 10.0;
                        }
                        while self.volume_scroll_accum <= -10.0 {
                            let _ = Command::new("wpctl")
                                .args([
                                    "set-volume",
                                    "-l",
                                    "1.0",
                                    "@DEFAULT_AUDIO_SINK@",
                                    "2%-",
                                ])
                                .spawn();
                            self.volume_scroll_accum += 10.0;
                        }
                    }
                }
            }
            Message::Wayland(update) => match update {
                WaylandUpdate::Init(tx) => {
                    self.wayland_sender = Some(tx);
                }
                WaylandUpdate::Toplevel(ToplevelUpdate::Add(info))
                | WaylandUpdate::Toplevel(ToplevelUpdate::Update(info)) => {
                    self.toplevels.insert(info.foreign_toplevel.clone(), info);
                }
                WaylandUpdate::Toplevel(ToplevelUpdate::Remove(handle)) => {
                    self.toplevels.remove(&handle);
                }
                WaylandUpdate::Workspace(ws) => {
                    self.active_workspaces = ws;
                }
                WaylandUpdate::Output(OutputUpdate::Add(out, info))
                | WaylandUpdate::Output(OutputUpdate::Update(out, info)) => {
                    self.outputs.insert(out, info);
                }
                WaylandUpdate::Output(OutputUpdate::Remove(out)) => {
                    self.outputs.remove(&out);
                }
                _ => {}
            },
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let icon_name = match self.mode {
            GestureMode::MinimizeAll => "window-minimize-symbolic",
            GestureMode::Volume => "audio-volume-high-symbolic",
        };

        let indicator = icon::from_name(icon_name).size(14).symbolic(true);

        let panel_h = self
            .core
            .applet
            .suggested_bounds
            .as_ref()
            .map(|b| b.height)
            .filter(|&h| h > 24.0)
            .unwrap_or_else(|| f32::from(self.core.applet.suggested_size(false).1).max(36.0));

        let box_h = (panel_h - 8.0).max(20.0);

        let inner_box = container(row![indicator].align_y(Alignment::Center))
            .width(Length::Fixed(280.0))
            .height(Length::Fixed(box_h))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(|_theme: &cosmic::Theme| {
                cosmic::iced::widget::container::Style {
                    border: cosmic::iced::Border {
                        color: cosmic::iced::Color::from_rgba(1.0, 1.0, 1.0, 0.25),
                        width: 1.0,
                        radius: 8.0.into(),
                    },
                    ..Default::default()
                }
            });

        let content = container(inner_box)
            .width(Length::Fixed(280.0))
            .height(Length::Fixed(panel_h))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center);

        let area = mouse_area(content)
            .on_press(Message::ToggleMode)
            .on_scroll(Message::Scrolled)
            .on_exit(Message::ResetScrollAccum);

        self.core.applet.autosize_window(area).into()
    }
}

fn main() -> cosmic::iced::Result {
    cosmic::applet::run::<GestureSpacer>(())
}
