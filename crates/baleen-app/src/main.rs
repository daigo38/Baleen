mod agent;
mod app;
mod assets;
mod bridge;
mod controls;
mod monitoring;
mod operations;
mod updater;

use app::{App, UserEvent};
use std::sync::Arc;
use std::time::{Duration, Instant};
use baleen_core::AppRequest;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let testing = args.iter().any(|argument| argument == "--self-test");
    let offscreen = testing || args.iter().any(|argument| argument == "--offscreen");
    let mut request: Option<AppRequest> = None;
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        if argument == "--open" {
            if let Some(next) = args.get(index + 1) {
                if let Some(parsed) = AppRequest::parse(next) {
                    request = Some(parsed);
                }
                index += 1;
            }
        } else if let Some(parsed) = AppRequest::parse(argument) {
            request = Some(parsed);
        }
        index += 1;
    }
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    let mut event_loop = event_loop;
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        if testing {
            event_loop.set_activation_policy(ActivationPolicy::Accessory);
            event_loop.set_activate_ignoring_other_apps(false);
        }
    }
    let proxy = event_loop.create_proxy();
    let menu_proxy = proxy.clone();
    muda::MenuEvent::set_event_handler(Some(Arc::new(move |event: muda::MenuEvent| {
        let _ = menu_proxy.send_event(UserEvent::Menu(event.id.0.clone()));
    })));
    let tray_proxy = proxy.clone();
    tray_icon::TrayIconEvent::set_event_handler(Some(move |event: tray_icon::TrayIconEvent| {
        if let tray_icon::TrayIconEvent::DoubleClick { .. } = event {
            let _ = tray_proxy.send_event(UserEvent::Menu("show".to_string()));
        }
    }));
    let mut app = App::new(proxy, testing, offscreen, request);
    app.setup(&event_loop);
    if let Some(code) = app.exit_code {
        app.shutdown();
        std::process::exit(code);
    }
    let mut next_tick = Instant::now() + Duration::from_secs(1);
    event_loop.run(move |event, _target, control_flow| {
        match event {
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                app.tick();
                next_tick = Instant::now() + Duration::from_secs(1);
            }
            Event::UserEvent(event) => app.handle_user_event(event),
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::CloseRequested => app.close_window(),
                WindowEvent::Focused(true) => {
                    if app.ready && app.loaded && app.visible() && !app.last_visible {
                        app.last_visible = true;
                        app.refresh(true, false, false);
                    }
                }
                WindowEvent::Destroyed => {
                    if app.exit_code.is_none() {
                        app.request_quit();
                    }
                }
                _ => {}
            },
            Event::Opened { urls } => {
                let urls: Vec<String> = urls.into_iter().map(|url| url.to_string()).collect();
                app.handle_urls(urls);
            }
            Event::Reopen { .. } => app.show(),
            Event::LoopDestroyed => app.shutdown(),
            _ => {}
        }
        if Instant::now() >= next_tick {
            app.tick();
            next_tick = Instant::now() + Duration::from_secs(1);
        }
        if let Some(code) = app.exit_code {
            if !app.shutting_down {
                app.shutdown();
            }
            *control_flow = ControlFlow::ExitWithCode(code);
        } else {
            *control_flow = ControlFlow::WaitUntil(next_tick);
        }
    });
}
