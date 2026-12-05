pub enum BotRouting {
    ResponseTags,
    DeskMcpTools,
}

pub struct Capabilities {
    pub bot_routing: BotRouting,
    pub text_only_one_shot: bool,
}

pub const AGY_CAPABILITIES: Capabilities = Capabilities {
    bot_routing: BotRouting::DeskMcpTools,
    text_only_one_shot: false,
};
