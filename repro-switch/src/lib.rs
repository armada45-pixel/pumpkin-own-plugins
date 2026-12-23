//! Test switches to reproduce two Pumpkin fixes in game (see README.md).

use pumpkin_plugin_api::{
    Context, EventHandler, EventRef, Plugin, PluginMetadata, Result, Server,
    command::{Command, CommandError, CommandNode, CommandSender, ConsumedArgs},
    commands::CommandHandler,
    events::{EntityPickupItemEvent, EventPriority, PlayerDeathEvent},
    permission::{Permission, PermissionDefault, PermissionLevel},
    register_plugin,
    text::TextComponent,
};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static KEEP_INVENTORY: AtomicBool = AtomicBool::new(false);
static CANCEL_ORBS: AtomicBool = AtomicBool::new(false);

/// The host prefixes "<Plugin>:" to a command permission without ':', so the full node is declared.
const PERMISSION: &str = "ReproSwitch:repro";

/// `LivingEntity::pickup` passes the picked-up entity's type id as `item-name`: "50" is `experience_orb` (26.x data).
/// The names are accepted too in case the host starts sending them.
fn is_orb(item_name: &str) -> bool {
    matches!(
        item_name,
        "50" | "experience_orb" | "minecraft:experience_orb"
    )
}

struct Death;
impl EventHandler<PlayerDeathEvent> for Death {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerDeathEvent>) {
        if KEEP_INVENTORY.load(Relaxed) {
            let _ = event.update(|e| e.keep_inventory = true);
        }
    }
}

struct Pickup;
impl EventHandler<EntityPickupItemEvent> for Pickup {
    async fn handle(&self, _server: Server, event: EventRef<'_, EntityPickupItemEvent>) {
        if CANCEL_ORBS.load(Relaxed) {
            let _ = event.update(|e| e.cancelled |= is_orb(&e.item_name));
        }
    }
}

/// `/repro ...`: sets the switch if one is given, then says where it stands.
struct Repro(Option<(&'static AtomicBool, bool)>);
impl CommandHandler for Repro {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        if let Some((switch, on)) = self.0 {
            switch.store(on, Relaxed);
        }
        let state = |s: &AtomicBool| if s.load(Relaxed) { "on" } else { "off" };
        sender.send_message(TextComponent::text(&format!(
            "[repro] keepinv: {}, orb cancel: {}",
            state(&KEEP_INVENTORY),
            state(&CANCEL_ORBS)
        )));
        Ok(1)
    }
}

fn switch(name: &str, flag: &'static AtomicBool) -> CommandNode {
    CommandNode::literal(name)
        .then(CommandNode::literal("on").execute(Repro(Some((flag, true)))))
        .then(CommandNode::literal("off").execute(Repro(Some((flag, false)))))
}

struct ReproSwitch;

impl Plugin for ReproSwitch {
    fn new() -> Self {
        ReproSwitch
    }

    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            name: "ReproSwitch".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            authors: vec!["armada45-pixel".into()],
            description: "Test switches to reproduce Pumpkin fixes. Never for a live server."
                .into(),
            dependencies: vec![],
            permissions: vec![],
        }
    }

    async fn on_load(&self, context: Context) -> Result<()> {
        context.register_permission(&Permission {
            node: PERMISSION.into(),
            description: "Use /repro".into(),
            default: PermissionDefault::Op(PermissionLevel::Two),
            children: vec![],
        })?;
        // Both handlers are blocking: only then can they change the event.
        context.register_event_handler::<PlayerDeathEvent, _>(Death, EventPriority::Normal, true);
        context.register_event_handler::<EntityPickupItemEvent, _>(
            Pickup,
            EventPriority::Normal,
            true,
        );
        let command = Command::new(&["repro".into()], "Switches for reproducing Pumpkin fixes")
            .execute(Repro(None))
            .then(switch("keepinv", &KEEP_INVENTORY))
            .then(switch("orb", &CANCEL_ORBS));
        context.register_command(command, PERMISSION.into()).await;
        Ok(())
    }
}

register_plugin!(ReproSwitch);
