mod agent;
mod icon;
mod lock;

use agent::{Agent, AgentEvent};
use std::sync::Arc;
use std::time::{Duration, Instant};
use strata_core::{LocalStore, Rule, Settings, SystemProbe};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|argument| argument == "--self-test") {
        if let Err(message) = self_test() {
            eprintln!("strata-agent self-test failed: {message}");
            std::process::exit(1);
        }
        return;
    }
    let event_loop = EventLoopBuilder::<AgentEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    let mut event_loop = event_loop;
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
        event_loop.set_activate_ignoring_other_apps(false);
    }
    let store = LocalStore::default();
    if store.prepare().is_err() {
        eprintln!("strata-agent cannot prepare its state directory");
        std::process::exit(1);
    }
    let lock_path = std::path::Path::new(&store.state()).join("agent.lock");
    let _agent_lock = match lock::acquire_agent_lock(&lock_path) {
        Ok(lock) => lock,
        Err(lock::LockError::Held) => return,
        Err(error) => {
            eprintln!("strata-agent cannot acquire its lock: {error}");
            std::process::exit(1);
        }
    };
    let proxy = event_loop.create_proxy();
    let menu_proxy = proxy.clone();
    muda::MenuEvent::set_event_handler(Some(Arc::new(move |event: muda::MenuEvent| {
        let _ = menu_proxy.send_event(AgentEvent::Menu(event.id.0.clone()));
    })));
    let tray_proxy = proxy.clone();
    tray_icon::TrayIconEvent::set_event_handler(Some(move |event: tray_icon::TrayIconEvent| {
        if let tray_icon::TrayIconEvent::DoubleClick { .. } = event {
            let _ = tray_proxy.send_event(AgentEvent::Menu("show".to_string()));
        }
    }));
    let mut agent = Agent::new(store, proxy);
    let mut next_tick = Instant::now();
    event_loop.run(move |event, _target, control_flow| {
        match event {
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                agent.tick();
                next_tick = Instant::now() + Duration::from_secs(1);
            }
            Event::UserEvent(event) => agent.handle_event(event),
            Event::LoopDestroyed => agent.shutdown(),
            _ => {}
        }
        if agent.exit_code.is_none() && Instant::now() >= next_tick {
            agent.tick();
            next_tick = Instant::now() + Duration::from_secs(1);
        }
        if let Some(code) = agent.exit_code {
            if !agent.shutting_down {
                agent.shutdown();
            }
            *control_flow = ControlFlow::ExitWithCode(code);
        } else {
            *control_flow = ControlFlow::WaitUntil(next_tick);
        }
    });
}

fn self_test() -> Result<(), String> {
    let store = LocalStore::default();
    let _settings: Settings = store
        .read("settings")
        .ok()
        .flatten()
        .unwrap_or_default();
    let _rules: Vec<Rule> = store.read("rules").ok().flatten().unwrap_or_default();
    let mut probe = SystemProbe::new();
    let sample = probe.read_default();
    if sample.physical == 0 {
        return Err("system probe returned no physical memory".to_string());
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "strata-agent-selftest-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let lock_path = dir.join("agent.lock");
    let result = (|| {
        let lock = lock::acquire_agent_lock(&lock_path).map_err(|error| error.to_string())?;
        if !lock::is_lock_held(&lock_path) {
            return Err("lock helper did not observe the held lock".to_string());
        }
        if !matches!(
            lock::acquire_agent_lock(&lock_path),
            Err(lock::LockError::Held)
        ) {
            return Err("lock helper allowed a duplicate acquisition".to_string());
        }
        drop(lock);
        if lock::is_lock_held(&lock_path) {
            return Err("lock helper reported a released lock as held".to_string());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result?;
    println!("strata-agent OK");
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn self_test_succeeds() {
        super::self_test().expect("self-test");
    }
}
