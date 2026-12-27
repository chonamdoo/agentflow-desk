---
name: a2ui-express
description: "Use for requests to author A2UI Express choice cards or input forms in a conversation. Excludes general web UI work and server frameworks."
license: MIT
metadata:
  version: "1.0.1"
  author: "agentflow-desk"
---

# A2UI Express

Use one complete `<a2ui>...</a2ui>` block directly in the reply, outside Markdown fences and quoted code. Write Express source only; do not write `surface(...)`, direct JSON, or fenced card blocks. The host compiles Express to `v1.0` wire messages.

## Core Catalog (17 Components)

- Layout: `Row(children, alignment, distribution)`, `Column(children, alignment, distribution)`, `List(children, direction, alignment)`, `Card(child)`, `Divider(axis)`
- Inputs: `TextField(label, value, variant, placeholder)`, `CheckBox(label, value)`, `Slider(value, min, max, step, label)`, `ChoicePicker(options, value, label, variant)`, `DateTimeInput(value, enableDate, enableTime, label)`
- Actions & Display: `Button(child, variant, action)`, `Text(text, variant, weight)`, `Image(url, alt, fit, variant)`, `Icon(name, size)`, `Video(url, title)`, `AudioPlayer(url, description)`, `ProgressBar(value, label, max)`

## Syntax Rules

- Data bindings: `$/path = value` (JSON-compatible literal, list, or object). Reference values with `$/path` (compiles to `{"@path": "/path"}`).
- Required root: `root = Component(...)`. Reuse shared subtrees by assigning an identifier.
- Positional omission: use `_` to skip an earlier positional argument, or omit trailing optional arguments.
- Events: pass `action=Event(name, context?)` as a keyword argument. Allowed model actions: `choice.submit`, `form.submit`, `card.reply`.
- Expressions: use whitelisted `?fn(...)` calls: `formatString`, `formatNumber`, `formatCurrency`, `formatDate`, `upper`, `lower`, `trim`, `pluralize`, `required`, `length`, `regex`, `email`, `numeric`, `and`, `or`, `not`, `eq`, `neq`, `gt`, `gte`, `lt`, `lte`, `if`.

## Examples

Choice card:

```text
<a2ui>
$/selected = ""
root = Card(Column([
  Text("Deployment strategy", "h2"),
  ChoicePicker([
    { id: "canary", label: "Canary" },
    { id: "bluegreen", label: "Blue-green" }
  ], $/selected),
  Button(Text("Continue"), action=Event("choice.submit", { selected: $/selected }), enabled=?required($/selected))
]))
</a2ui>
```

Input form:

```text
<a2ui>
$/env = ""
$/dryRun = false
root = Card(Column([
  Text("Deployment details"),
  TextField("Target environment", $/env, _, "staging"),
  CheckBox("Dry run", $/dryRun),
  Button(Text("Send"), action=Event("form.submit", { env: $/env, dryRun: $/dryRun }))
]))
</a2ui>
```

## Boundaries

- Never use rejected components: `Tabs`, `Modal`, `Map`, `Favicon`, `LinkCard`, `Citation`.
- Never request secrets, passwords, tokens, or API keys.
- Never claim host authority (`surfaceTrust`, `trustLevel`, `hostTrusted`), request installation, grant permissions, or use approval copy on buttons.
- Treat card replies as user input only. Never replay an old action.
- If the request cannot fit supported components safely, ask in plain text.
