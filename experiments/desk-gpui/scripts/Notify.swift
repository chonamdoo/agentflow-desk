import Foundation
import UserNotifications

struct Request: Decodable {
    let id: String?
    let title: String?
    let body: String?
}

func finish(_ status: String) -> Never {
    print("{\"status\":\"\(status)\"}")
    exit(status == "ok" ? 0 : 1)
}

guard Bundle.main.bundleIdentifier != nil,
      let line = readLine(),
      let request = try? JSONDecoder().decode(Request.self, from: Data(line.utf8))
else { finish("unavailable") }

let center = UNUserNotificationCenter.current()
center.requestAuthorization(options: [.alert]) { allowed, _ in
    guard allowed else { finish("denied") }
    guard let id = request.id, let title = request.title else { finish("ok") }
    let content = UNMutableNotificationContent()
    content.title = title
    content.body = request.body ?? ""
    center.add(UNNotificationRequest(identifier: id, content: content, trigger: nil)) { error in
        finish(error == nil ? "ok" : "unavailable")
    }
}
dispatchMain()
