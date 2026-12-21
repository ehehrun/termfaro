import SwiftUI

struct LighthouseLoader: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var sweepStart = Date()

    let label: LocalizedStringKey
    var showsLabel = false
    var animates = true

    var body: some View {
        HStack {
            TimelineView(.animation(paused: reduceMotion || !animates)) { timeline in
                let elapsed = timeline.date.timeIntervalSince(sweepStart)
                let phase = elapsed.truncatingRemainder(dividingBy: 1.8) / 1.8
                let angle = reduceMotion || !animates ? 0 : phase * 2 * .pi
                let horizontalScale = CGFloat(cos(angle))
                let depth = sin(angle)
                let front = max(0, depth)

                Canvas { context, _ in
                    var beam = context
                    beam.concatenate(CGAffineTransform(
                        a: horizontalScale, b: 0, c: 0, d: 1,
                        tx: Self.lampCenter.x * (1 - horizontalScale), ty: 0
                    ))

                    context.fill(Self.tile, with: .color(Self.navy))
                    beam.fill(Self.beam, with: .color(Self.warm.opacity(0.74 - 0.38 * max(0, -depth))))
                    context.fill(Self.tower, with: .color(Self.cream))
                    context.fill(Self.stripe, with: .color(Self.red))
                    context.fill(Self.cabin, with: .color(Self.cream))
                    context.fill(Self.window, with: .color(Self.navy))
                    context.fill(Self.roof, with: .color(Self.red))
                    context.stroke(Self.base, with: .color(Self.silver), style: StrokeStyle(lineWidth: 2, lineCap: .round))

                    if front > 0 {
                        beam.fill(Self.beam, with: .color(Self.warm.opacity(0.92 * front)))
                        context.fill(Self.glow, with: .color(Self.warm.opacity(0.62 * front)))
                    }
                    context.fill(Self.lamp, with: .color(Self.cream))
                }
            }
            .frame(width: 32, height: 32)
            if showsLabel { Text(label) }
        }
        .accessibilityRepresentation { ProgressView(label) }
    }

    private static let navy = color(0x17273D)
    private static let cream = color(0xFFF2DC)
    private static let red = color(0xF5654C)
    private static let silver = color(0xD8E5F0)
    private static let warm = color(0xFFE2A4)

    private static let tile = Path(roundedRect: CGRect(x: 1, y: 1, width: 30, height: 30), cornerRadius: 7)
    private static let tower = polygon([.init(x: 13, y: 15), .init(x: 19, y: 15), .init(x: 21, y: 25), .init(x: 11, y: 25)])
    private static let stripe = polygon([.init(x: 12.2, y: 19), .init(x: 19.8, y: 19), .init(x: 20.4, y: 22), .init(x: 11.6, y: 22)])
    private static let cabin = Path(roundedRect: CGRect(x: 12, y: 10, width: 8, height: 6), cornerRadius: 1.2)
    private static let window = Path(CGRect(x: 13, y: 11.5, width: 6, height: 3))
    private static let roof = polygon([.init(x: 10.5, y: 11), .init(x: 16, y: 6), .init(x: 21.5, y: 11)])
    private static let base = Path { $0.addLines([.init(x: 10, y: 25), .init(x: 22, y: 25)]) }
    private static let lampCenter = CGPoint(x: 16, y: 13)
    private static let beam = polygon([lampCenter, .init(x: 27, y: 9.5), .init(x: 27, y: 16.5)])
    private static let glow = lampPath(radius: 2.7)
    private static let lamp = lampPath(radius: 1.35)

    private static func lampPath(radius: CGFloat) -> Path {
        Path(ellipseIn: CGRect(
            x: lampCenter.x - radius, y: lampCenter.y - radius,
            width: radius * 2, height: radius * 2
        ))
    }

    private static func polygon(_ points: [CGPoint]) -> Path {
        Path { path in
            path.addLines(points)
            path.closeSubpath()
        }
    }

    private static func color(_ rgb: UInt32) -> Color {
        Color(
            red: Double((rgb >> 16) & 0xFF) / 255,
            green: Double((rgb >> 8) & 0xFF) / 255,
            blue: Double(rgb & 0xFF) / 255
        )
    }
}
