#!/bin/sh
set -eu
umask 077
repo=$(cd "$1" && cd "$(git rev-parse --show-toplevel)" && pwd -P)
gate=$2
ref=${3:-refs/heads/main}
key=$(printf %s "$repo" | shasum -a 256 | cut -c1-16)
label=local.agentflow.outer-loop.$key
base="$HOME/Library/Application Support/AgentFlow/OuterLoop/$key"
job="$HOME/Library/LaunchAgents/$label.plist"
domain=gui/$(id -u)
test -x "$gate"
if [ -e "$job" ] || [ -e "$base" ]; then
  echo "Existing installation: $base" >&2
  exit 1
fi
mkdir -p "$base/results" "$HOME/Library/LaunchAgents"
cp "$gate" "$base/af-review-gate"
chmod 700 "$base/af-review-gate"
if [ "$#" -eq 4 ]; then
  cp "$4" "$base/results/cases.json"
fi
plutil -create xml1 "$job"
plutil -insert Label -string "$label" "$job"
plutil -insert WorkingDirectory -string "$repo" "$job"
plutil -insert ProgramArguments -array "$job"
plutil -insert ProgramArguments.0 -string "$base/af-review-gate" "$job"
plutil -insert ProgramArguments.1 -string outer-loop "$job"
plutil -insert ProgramArguments.2 -string daily "$job"
plutil -insert ProgramArguments.3 -string "$base/results" "$job"
plutil -insert ProgramArguments.4 -string "$ref" "$job"
plutil -insert StartCalendarInterval -dictionary "$job"
plutil -insert StartCalendarInterval.Hour -integer 9 "$job"
plutil -insert StartCalendarInterval.Minute -integer 0 "$job"
plutil -insert EnvironmentVariables -dictionary "$job"
plutil -insert EnvironmentVariables.PATH -string /usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin "$job"
plutil -insert StandardErrorPath -string "$base/error.log" "$job"
plutil -insert Umask -integer 63 "$job"
plutil -insert Nice -integer 5 "$job"
plutil -lint "$job"
config="$base/mcp.json"
plutil -create xml1 "$config"
plutil -insert mcpServers -dictionary "$config"
server="mcpServers.review_$key"
plutil -insert "$server" -dictionary "$config"
plutil -insert "$server.command" -string "$base/af-review-gate" "$config"
plutil -insert "$server.args" -array "$config"
plutil -insert "$server.args.0" -string outer-loop "$config"
plutil -insert "$server.args.1" -string mcp "$config"
plutil -insert "$server.args.2" -string "$base/results" "$config"
plutil -convert json "$config"
printf '%s\n' "$base"
launchctl bootstrap "$domain" "$job"
launchctl kickstart "$domain/$label"
