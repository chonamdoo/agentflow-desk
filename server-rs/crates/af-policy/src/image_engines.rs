use crate::providers::CODEX_IMAGE_ENGINE_ID;

macro_rules! image_engines {
    (cli: $cli:ident; $($variant:ident => ($id:expr, $label:literal, $model:literal)),+ $(,)?) => {
        /// An image generation engine this build can call.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ImageEngine {
            $($variant),+
        }

        impl ImageEngine {
            /// Every registered engine, in the order clients list them.
            pub const ALL: [Self; [$(Self::$variant),+].len()] = [$(Self::$variant),+];

            /// The engine that runs through an installed CLI instead of an API key.
            pub const CLI: Self = Self::$cli;

            pub const fn id(self) -> &'static str {
                match self {
                    $(Self::$variant => $id),+
                }
            }

            pub const fn label(self) -> &'static str {
                match self {
                    $(Self::$variant => $label),+
                }
            }

            pub const fn default_model(self) -> &'static str {
                match self {
                    $(Self::$variant => $model),+
                }
            }
        }
    };
}

image_engines! {
    cli: Codex;
    Codex => (CODEX_IMAGE_ENGINE_ID, "Codex", "gpt-image-1"),
    Gemini => ("gemini", "Gemini", "gemini-2.5-flash-image"),
    OpenAi => ("openai", "OpenAI Images", "gpt-image-1"),
}

impl ImageEngine {
    /// Returns the engine registered under exactly this id.
    pub fn from_id(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|engine| engine.id() == raw)
    }
}

#[cfg(test)]
mod tests {
    use super::ImageEngine;

    #[test]
    fn every_registered_image_engine_is_found_by_its_own_id_only() {
        for engine in ImageEngine::ALL {
            assert_eq!(ImageEngine::from_id(engine.id()), Some(engine));
            assert!(!engine.label().is_empty());
            assert!(!engine.default_model().is_empty());
        }
        for other in ["auto", "none", "newengine", "Codex"] {
            assert_eq!(ImageEngine::from_id(other), None, "{other}");
        }
    }
}
