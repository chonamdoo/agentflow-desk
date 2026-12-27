use desk_protocol::{RoomSummary, UpdateRoomRequest};
use gpui::{
    App, AppContext, Context, Div, Entity, InteractiveElement, ParentElement, Styled, Window, div,
    px, rgb,
};

use crate::bots_pane::{
    BotsComposerPaste, BotsCopySelection, BotsCutSelection, BotsPane, BotsSelectAll,
    build_update_room_members_request_with_context,
};
use crate::features::qa::browser_field::BrowserField;
use crate::theme::{ThemeMode, ThemePalette, space, type_scale};

pub(crate) const ROOM_NAME_REQUIRED_MESSAGE: &str = "그룹 이름을 적어 주세요.";

pub(crate) enum RoomEdit {
    Send(UpdateRoomRequest),
    Unchanged,
    NameMissing,
    NoMembers,
}

pub(crate) struct RoomNameEdit {
    field: Entity<BrowserField>,
    opened_name: String,
    opened_members: Vec<String>,
    opened_coordinator_id: Option<String>,
    opened_turn_seq: i64,
}

impl RoomNameEdit {
    pub(crate) fn open(room: &RoomSummary, theme: ThemeMode, cx: &mut Context<BotsPane>) -> Self {
        let field = cx.new(|cx| {
            let mut field = BrowserField::new("그룹 이름", cx);
            field.set_theme(theme, cx);
            field.set_text(&room.name, cx);
            field
        });
        Self {
            field,
            opened_name: room.name.clone(),
            opened_members: room.member_bot_ids(),
            opened_coordinator_id: room.coordinator_bot_id.clone(),
            opened_turn_seq: room.turn_seq,
        }
    }

    pub(crate) fn field(&self) -> &Entity<BrowserField> {
        &self.field
    }

    pub(crate) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.field.read(cx).is_focused(window)
    }

    pub(crate) fn edit(&self, members: &[String], cx: &Context<BotsPane>) -> RoomEdit {
        room_edit(
            (
                &self.opened_name,
                &self.opened_members,
                self.opened_coordinator_id.as_deref(),
                self.opened_turn_seq,
            ),
            self.field.read(cx).text(),
            members,
        )
    }

    pub(crate) fn row(&self, palette: &'static ThemePalette, cx: &mut Context<BotsPane>) -> Div {
        let paste = self.field.clone();
        let copy = self.field.clone();
        let cut = self.field.clone();
        let select_all = self.field.clone();
        div()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .on_action(cx.listener(move |_, _: &BotsComposerPaste, window, cx| {
                shortcut(&paste, "v", window, cx);
            }))
            .on_action(cx.listener(move |_, _: &BotsCopySelection, window, cx| {
                shortcut(&copy, "c", window, cx);
            }))
            .on_action(cx.listener(move |_, _: &BotsCutSelection, window, cx| {
                shortcut(&cut, "x", window, cx);
            }))
            .on_action(cx.listener(move |_, _: &BotsSelectAll, window, cx| {
                shortcut(&select_all, "a", window, cx);
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg2))
                    .child("그룹 이름"),
            )
            .child(self.field.clone())
    }
}

fn shortcut(
    field: &Entity<BrowserField>,
    key: &str,
    window: &mut Window,
    cx: &mut Context<BotsPane>,
) {
    field.update(cx, |field, cx| {
        field.run_shortcut(key, window, cx);
    });
}

fn room_edit(
    opened: (&str, &[String], Option<&str>, i64),
    typed_name: &str,
    members: &[String],
) -> RoomEdit {
    let (opened_name, opened_members, opened_coordinator_id, opened_turn_seq) = opened;
    let name = typed_name.trim();
    if name.is_empty() {
        return RoomEdit::NameMissing;
    }
    let mut request = if members == opened_members {
        UpdateRoomRequest::default()
    } else if let Some(request) = build_update_room_members_request_with_context(
        members,
        opened_coordinator_id,
        opened_turn_seq,
    ) {
        request
    } else {
        return RoomEdit::NoMembers;
    };
    request.name = (name != opened_name.trim()).then(|| name.to_string());
    if request == UpdateRoomRequest::default() {
        RoomEdit::Unchanged
    } else {
        RoomEdit::Send(request)
    }
}

#[cfg(test)]
mod tests {
    use super::{RoomEdit, room_edit};

    fn list(ids: &[&str]) -> Vec<String> {
        ids.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn only_what_changed_is_sent() {
        let opened = list(&["a", "b"]);
        let sent = |name: &str, members: &[&str]| match room_edit(
            ("배포 팀", &opened, Some("a"), 7),
            name,
            &list(members),
        ) {
            RoomEdit::Send(req) => Some((
                req.name,
                req.member_bot_ids,
                req.coordinator_bot_id,
                req.turn_seq,
            )),
            _ => None,
        };
        assert_eq!(
            sent("  출시 팀 ", &["a", "b"]),
            Some((Some("출시 팀".to_string()), None, None, None))
        );
        assert_eq!(
            sent("배포 팀", &["b", "a"]),
            Some((None, Some(list(&["b", "a"])), None, Some(7)))
        );
        assert_eq!(
            sent("출시 팀", &["b"]),
            Some((
                Some("출시 팀".to_string()),
                Some(list(&["b"])),
                Some("b".to_string()),
                Some(7)
            ))
        );
        assert!(matches!(
            room_edit(("배포 팀", &opened, Some("a"), 7), "배포 팀 ", &opened),
            RoomEdit::Unchanged
        ));
        assert!(matches!(
            room_edit(("배포 팀", &opened, Some("a"), 7), "  ", &list(&["b"])),
            RoomEdit::NameMissing
        ));
        assert!(matches!(
            room_edit(("배포 팀", &opened, Some("a"), 7), "배포 팀", &[]),
            RoomEdit::NoMembers
        ));
    }
}
