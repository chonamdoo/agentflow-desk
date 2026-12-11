route_url=""
for arg do
    case "$arg" in
        mcp_servers.afdesk.url=*) route_url=$(printf '%s' "$arg" | cut -d'"' -f2) ;;
        *'"mcpServers":{"afdesk":'*) route_url=$(printf '%s' "$arg" | sed -n 's/.*"url":"\([^"]*\)".*/\1/p') ;;
    esac
done
native_tool() {
    result=$(printf 'Authorization: Bearer %s\n' "$AFDESK_ROOM_ROUTE_TOKEN" | curl -q --noproxy '*' -fsS "$route_url" -H @- -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' -H 'MCP-Protocol-Version: 2025-06-18' --data-binary "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}")
    case "$result" in *'"isError":false'*) return 0 ;; *) printf '%s\n' "$result" >&2; return 1 ;; esac
}
