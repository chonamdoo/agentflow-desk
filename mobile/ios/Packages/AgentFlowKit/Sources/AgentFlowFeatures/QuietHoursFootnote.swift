import SwiftUI

struct QuietHoursFootnote: View {
    static let text = "이 시간에는 이 iPhone이 스스로 만드는 알림을 울리지 않고 대기함에만 쌓습니다. "
        + "컴퓨터가 보내는 알림은 앱을 보고 있어도 이 시간에 소리와 함께 올 수 있습니다."

    var body: some View {
        Text(Self.text)
    }
}
