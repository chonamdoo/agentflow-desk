ask_to_run() {
  answer=""
  printf '%s\n' '{"jsonrpc":"2.0","id":900,"method":"session/request_permission","params":{"sessionId":"__SESSION__","toolCall":{"toolCallId":"ask","kind":"execute","title":"npm test","rawInput":{"command":"npm test"}},"options":[{"optionId":"once","name":"Once","kind":"allow_once"},{"optionId":"no","name":"No","kind":"reject_once"}]}}'
  IFS= read -r -t 1 answer || :
  case "$answer" in
    *'"optionId":"once"'*) answer=allowed-at-once ;;
    *'"optionId":"no"'*) answer=refused ;;
    *) answer=waiting ;;
  esac
}
