//! Layer 2 bridges between `sunrise-essentials` and `sunrise-plugin-sdk`.

use crate::{PlayerId, to_sdk_player_id};
pub use sunrise_plugin_sdk::component::Component as SdkComponent;
pub use sunrise_plugin_sdk::feedback::{
    FeedbackEvent as SdkFeedbackEvent, FeedbackSink as SdkFeedbackSink,
    RecordingFeedbackSink as SdkRecordingFeedbackSink, Title as SdkTitle,
};
pub use sunrise_plugin_sdk::scheduler::{
    Scheduler as SdkScheduler, SchedulerOwner as SdkSchedulerOwner, TaskHandle as SdkTaskHandle,
    TaskId as SdkTaskId, TaskSchedule as SdkTaskSchedule, TestScheduler as SdkTestScheduler,
};

/// Convert a legacy `&`/`§` formatted string into an SDK [`SdkComponent`].
pub fn to_sdk_component(legacy: &str) -> SdkComponent {
    SdkComponent::from_legacy(legacy)
}

/// Convert an SDK [`SdkComponent`] back into a legacy `§`-formatted string.
pub fn from_sdk_component(component: &SdkComponent) -> String {
    component.to_legacy()
}

/// Send an action-bar feedback message to a player through an SDK [`SdkFeedbackSink`].
pub fn send_action_bar_feedback<S: SdkFeedbackSink>(sink: &mut S, player: PlayerId, message: &str) {
    let component = to_sdk_component(message);
    sink.send_action_bar(to_sdk_player_id(player), &component);
}

/// Send a title/subtitle feedback notification to a player through an SDK [`SdkFeedbackSink`].
pub fn send_title_feedback<S: SdkFeedbackSink>(
    sink: &mut S,
    player: PlayerId,
    title: &str,
    subtitle: &str,
    fade_in_ticks: u32,
    stay_ticks: u32,
    fade_out_ticks: u32,
) {
    let sdk_title = SdkTitle::new(
        to_sdk_component(title),
        to_sdk_component(subtitle),
        fade_in_ticks,
        stay_ticks,
        fade_out_ticks,
    );
    sink.send_title(to_sdk_player_id(player), &sdk_title);
}

/// Schedule a delayed action (e.g. teleport warmup) on an SDK [`SdkScheduler`].
///
/// The owner token comes from the plugin context (`ctx.scheduler_owner()`): on 5.0 a scheduler
/// only accepts tasks for the plugin that minted it.
pub fn schedule_delayed_action<S, F>(
    scheduler: &mut S,
    owner: SdkSchedulerOwner,
    delay_ticks: u64,
    action: F,
) -> sunrise_plugin_sdk::error::SdkResult<SdkTaskId>
where
    S: SdkScheduler,
    F: FnMut(&mut SdkTaskHandle) + Send + Sync + 'static,
{
    let schedule = if delay_ticks == 0 {
        SdkTaskSchedule::Immediate
    } else {
        SdkTaskSchedule::Delayed(delay_ticks)
    };
    scheduler.schedule_without_server(&owner, schedule, Box::new(action))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    #[test]
    fn component_round_trips_legacy_text() {
        let comp = to_sdk_component("&aTeleporting in &e3s");
        assert_eq!(comp.to_plain_text(), "Teleporting in 3s");
        let legacy = from_sdk_component(&comp);
        assert_eq!(to_sdk_component(&legacy), comp);
    }

    #[test]
    fn feedback_helpers_record_action_bar_and_title() {
        let mut sink = SdkRecordingFeedbackSink::new();
        let player: PlayerId = 42;

        send_action_bar_feedback(&mut sink, player, "&6Warmup: 3s");
        send_title_feedback(
            &mut sink,
            player,
            "&aTeleported",
            "&7Welcome home",
            5,
            40,
            10,
        );

        assert_eq!(sink.len(), 2);
        let events = sink.take_events();
        assert_eq!(
            events[0],
            SdkFeedbackEvent::ActionBar {
                player: to_sdk_player_id(player),
                text: to_sdk_component("&6Warmup: 3s"),
            }
        );
        assert_eq!(
            events[1],
            SdkFeedbackEvent::Title {
                player: to_sdk_player_id(player),
                title: SdkTitle::new(
                    to_sdk_component("&aTeleported"),
                    to_sdk_component("&7Welcome home"),
                    5,
                    40,
                    10,
                ),
            }
        );
    }

    #[test]
    fn delayed_action_runs_after_ticks_and_can_be_cancelled()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let mut host = sunrise_plugin_sdk::live_host::LiveServerHost::new();
        let ctx = host.plugin_context("sunrise-essentials");
        let mut scheduler = SdkTestScheduler::new();
        let executed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&executed);

        // A token is minted per call site, so nothing here depends on it being `Copy`.
        let task_id =
            schedule_delayed_action(&mut scheduler, ctx.scheduler_owner(), 3, move |_| {
                flag.store(true, Ordering::SeqCst);
            })?;
        assert!(scheduler.is_scheduled(task_id));

        scheduler.tick();
        scheduler.tick();
        assert!(!executed.load(Ordering::SeqCst));

        scheduler.tick();
        assert!(executed.load(Ordering::SeqCst));

        let cancelled_flag = Arc::new(AtomicBool::new(false));
        let flag2 = Arc::clone(&cancelled_flag);
        let cancel_id =
            schedule_delayed_action(&mut scheduler, ctx.scheduler_owner(), 2, move |_| {
                flag2.store(true, Ordering::SeqCst);
            })?;
        scheduler.cancel(&ctx.scheduler_owner(), cancel_id)?;
        scheduler.tick();
        scheduler.tick();
        assert!(!cancelled_flag.load(Ordering::SeqCst));
        Ok(())
    }
}
