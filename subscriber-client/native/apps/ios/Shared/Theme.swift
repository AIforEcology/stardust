import SwiftUI

// The extension popup's and desktop panel's colors (apps/desktop/ui/panel.css).
extension Color {
    static let sgBg = Color(red: 0x0D / 255, green: 0x14 / 255, blue: 0x11 / 255)
    static let sgPanel = Color(red: 0x16 / 255, green: 0x20 / 255, blue: 0x1B / 255)
    static let sgText = Color(red: 0xE8 / 255, green: 0xF1 / 255, blue: 0xEC / 255)
    static let sgMuted = Color(red: 0x8A / 255, green: 0xA3 / 255, blue: 0x97 / 255)
    static let sgAccent = Color(red: 0x4A / 255, green: 0xE8 / 255, blue: 0x7A / 255)
    static let sgLine = Color(red: 0x23 / 255, green: 0x31 / 255, blue: 0x2A / 255)
    static let sgWarn = Color(red: 0xF0 / 255, green: 0xA0 / 255, blue: 0x30 / 255)

    /// Grade colors, as in the popup.
    static func grade(_ code: String?) -> Color {
        switch code?.first {
        case "C": return Color(red: 0xE6 / 255, green: 0xCF / 255, blue: 0x2E / 255)
        case "D": return Color(red: 0xF0 / 255, green: 0xA0 / 255, blue: 0x30 / 255)
        case "E": return Color(red: 0xF0 / 255, green: 0x7A / 255, blue: 0x3A / 255)
        case "F": return Color(red: 0xF0 / 255, green: 0x56 / 255, blue: 0x4A / 255)
        default: return .sgAccent
        }
    }
}

struct SectionTitle: View {
    let text: String
    var body: some View {
        Text(text.uppercased()).font(.system(size: 11)).kerning(1).foregroundStyle(Color.sgMuted)
            .padding(.bottom, 4)
    }
}

struct Note: View {
    let text: String
    var color: Color = .sgMuted
    var body: some View {
        Text(text).font(.system(size: 12)).foregroundStyle(color).padding(.top, 4)
    }
}

/// Core display rows ({type: value|heading|sub|note}), like the popup's markup.
struct Rows: View {
    let rows: [[String: Any]]
    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            ForEach(Array(rows.enumerated()), id: \.offset) { _, r in
                let type = r["type"] as? String
                if type == "heading" {
                    Text(r["text"] as? String ?? "").font(.system(size: 11)).foregroundStyle(Color.sgMuted)
                        .padding(.top, 6)
                } else if type == "note" {
                    Note(text: r["text"] as? String ?? "")
                } else {
                    HStack(alignment: .top) {
                        Text(r["label"] as? String ?? "").foregroundStyle(Color.sgMuted)
                        Spacer()
                        Text(r["value"] as? String ?? "").foregroundStyle(Color.sgText)
                            .multilineTextAlignment(.trailing)
                    }
                    .font(.system(size: 13))
                    .padding(.leading, type == "sub" ? 10 : 0)
                }
            }
        }
    }
}

struct RowsWithMore: View {
    let rows: [[String: Any]]
    let more: [[String: Any]]
    @State private var open = false
    var body: some View {
        VStack(alignment: .leading) {
            Rows(rows: rows)
            if !more.isEmpty {
                Button(open ? "▾ More detail" : "▸ More detail") { open.toggle() }
                    .font(.system(size: 12)).foregroundStyle(Color.sgAccent).padding(.top, 4)
                if open { Rows(rows: more) }
            }
        }
    }
}
