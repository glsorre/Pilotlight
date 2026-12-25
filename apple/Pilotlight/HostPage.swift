import SwiftUI

/// The parts of the host page. The raw value is kept, so that the page opens where the user left it.
enum HostTab: String, CaseIterable {
    case overview, containers, agents, projects, vitals

    var title: String {
        switch self {
        case .overview: "Overview"
        case .containers: "Containers"
        case .agents: "Agents"
        case .projects: "Projects"
        case .vitals: "Vitals"
        }
    }

    /// Where there is room for it. The host agent is something else.
    var fullTitle: String { self == .agents ? "Coding agents" : title }

    var symbol: String {
        switch self {
        case .overview: "square.grid.2x2"
        case .containers: "shippingbox"
        case .agents: ItemKind.codingAgent.symbol
        case .projects: "hammer"
        case .vitals: "waveform.path.ecg"
        }
    }

    /// Where the page remembers its tab.
    static let key = "hostTab"

    /// The tab that lists the quick actions with this title.
    static func of(_ section: String) -> HostTab { allCases.first { $0.lists(section) } ?? .overview }

    /// Whether it lists the quick actions with this title. Those that are new to the app are in Projects.
    func lists(_ section: String) -> Bool {
        switch self {
        case .overview, .vitals: false
        case .containers: section == "Containers"
        case .agents: section == "Coding agent sessions"
        case .projects: !HostTab.containers.lists(section) && !HostTab.agents.lists(section)
        }
    }
}

/// The host page: how the Mac reaches the host, then one tab at a time.
struct HostPage: View {
    let host: HostSettings
    @Binding var asked: AskedAction?
    @AppStorage(HostTab.key) private var chosen = HostTab.overview
    /// Here, so that a visit to another tab does not fold them again.
    @State private var openGroups: Set<String> = []
    @State private var showsInactive = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                HostHeader(host: host)
                if host.sshName == nil {
                    // No quick actions, so the vitals are all there is.
                    HostFacts(host: host)
                    if host.outsideAddress != nil { SshRouteSection(host: host) }
                    HostVitals(host: host)
                } else {
                    HostTabs(host: host, selection: $chosen)
                    switch chosen {
                    case .overview:
                        MainAndSide {
                            quickActions
                            HostSide(host: host) { chosen = .vitals }
                        }
                    case .containers, .agents, .projects: quickActions
                    case .vitals: HostVitals(host: host)
                    }
                }
            }
            .padding(20)
            .frame(maxWidth: 1200)
            .frame(maxWidth: .infinity)
        }
    }

    private var quickActions: some View {
        QuickActionsView(
            host: host, tab: chosen, asked: $asked, openGroups: $openGroups, showsInactive: $showsInactive
        )
    }
}

/// Not a segmented picker: that cannot show what runs, waits or fails in a tab.
struct HostTabs: View {
    let host: HostSettings
    @Binding var selection: HostTab
    @Environment(AppModel.self) private var model

    var body: some View {
        // In a small window, without the symbols.
        ViewThatFits(in: .horizontal) {
            bar(showsSymbols: true)
            bar(showsSymbols: false)
        }
    }

    private func bar(showsSymbols: Bool) -> some View {
        HStack(spacing: 2) {
            ForEach(HostTab.allCases, id: \.self) { button($0, showsSymbol: showsSymbols) }
        }
        .padding(2)
        .background(.quinary, in: RoundedRectangle(cornerRadius: 8))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Parts of the page")
    }

    private func button(_ tab: HostTab, showsSymbol: Bool) -> some View {
        let isSelected = tab == selection
        let items = self.items(of: tab)
        let active = items.filter(\.isActive).count
        let mark = self.mark(of: items)
        return Button { selection = tab } label: {
            HStack(spacing: 5) {
                if showsSymbol { Image(systemName: tab.symbol).foregroundStyle(.secondary) }
                Text(tab.title).fontWeight(isSelected ? .medium : .regular)
                if active > 0 { Text("\(active)").foregroundStyle(.secondary).monospacedDigit() }
                if let mark { ToneMark(tone: mark) }
            }
            .lineLimit(1)
            .fixedSize()
            .padding(.horizontal, 6)
            .padding(.vertical, 5)
            .frame(maxWidth: .infinity)
            .background(
                isSelected ? AnyShapeStyle(.quaternary) : AnyShapeStyle(.clear), in: RoundedRectangle(cornerRadius: 6)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .keyboardShortcut(shortcut(of: tab), modifiers: .command)
        .help(help(of: tab, mark: mark))
        .accessibilityLabel(tab.fullTitle)
        .accessibilityValue(value(active: active, mark: mark))
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    private func items(of tab: HostTab) -> [QuickActionItem] {
        (model.quickActions[host.id] ?? []).flatMap { section -> [QuickActionItem] in
            guard tab.lists(section.title), case .items(let items) = section.content else { return [] }
            return items
        }
    }

    /// A build that failed is over, so it needs no mark until the next one.
    private func mark(of items: [QuickActionItem]) -> QuickActionTone? {
        if items.contains(where: { $0.tone == .waiting }) { return .waiting }
        if items.contains(where: { $0.tone == .failed && $0.isActive }) { return .failed }
        return nil
    }

    private func shortcut(of tab: HostTab) -> KeyEquivalent {
        let index = HostTab.allCases.firstIndex(of: tab) ?? 0
        return KeyEquivalent(Character("\(index + 1)"))
    }

    private func help(of tab: HostTab, mark: QuickActionTone?) -> String {
        let index = HostTab.allCases.firstIndex(of: tab) ?? 0
        let why = text(of: mark).map { ": \($0)" } ?? ""
        return "\(tab.fullTitle)\(why) (⌘\(index + 1))"
    }

    private func value(active: Int, mark: QuickActionTone?) -> String {
        [active > 0 ? "\(active) active" : nil, text(of: mark)].compactMap { $0 }.joined(separator: ", ")
    }

    private func text(of mark: QuickActionTone?) -> String? {
        switch mark {
        case .waiting: "waits for you"
        case .failed: "has a problem"
        default: nil
        }
    }
}

/// Two views beside each other, the second one narrow. Below each other if there is no room.
struct MainAndSide: Layout {
    var sideWidth: CGFloat = 260
    var minMainWidth: CGFloat = 400
    var spacing: CGFloat = 20

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = min(proposal.width ?? minMainWidth, 10_000)
        let heights = self.heights(subviews, width: width)
        let gaps = spacing * CGFloat(max(subviews.count - 1, 0))
        let height = isWide(width) ? heights.max() ?? 0 : heights.reduce(0, +) + gaps
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let heights = self.heights(subviews, width: bounds.width)
        var place = CGPoint(x: bounds.minX, y: bounds.minY)
        for (index, view) in subviews.enumerated() {
            let width = self.width(of: index, in: bounds.width)
            view.place(at: place, proposal: ProposedViewSize(width: width, height: heights[index]))
            if isWide(bounds.width) {
                place.x += width + spacing
            } else {
                place.y += heights[index] + spacing
            }
        }
    }

    private func isWide(_ width: CGFloat) -> Bool { width >= minMainWidth + spacing + sideWidth }

    private func width(of index: Int, in width: CGFloat) -> CGFloat {
        guard isWide(width) else { return width }
        return index == 0 ? width - spacing - sideWidth : sideWidth
    }

    private func heights(_ subviews: Subviews, width: CGFloat) -> [CGFloat] {
        subviews.enumerated().map { index, view in
            view.sizeThatFits(ProposedViewSize(width: self.width(of: index, in: width), height: nil)).height
        }
    }
}

/// What to know about the host at a glance, beside the quick actions.
private struct HostSide: View {
    let host: HostSettings
    let openVitals: () -> Void
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let summaries = model.vitalsSummaries(of: host.id) {
                Text("Vitals").font(.headline).accessibilityAddTraits(.isHeader).frame(minHeight: 22)
                Button(action: openVitals) {
                    VitalsGlance(summaries: summaries, graphs: model.shownGraphs(of: host.id))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help("Show all vitals")
                .accessibilityHint("Shows all vitals")
            }
            HostFacts(host: host)
            if host.outsideAddress != nil { SshRouteSection(host: host) }
        }
    }
}

/// All that the host agent reports, or that is read over SSH without one.
private struct HostVitals: View {
    let host: HostSettings
    @Environment(AppModel.self) private var model

    var body: some View {
        if let summaries = model.vitalsSummaries(of: host.id) {
            VStack(alignment: .leading, spacing: 12) {
                VitalsView(summaries: summaries, graphs: model.shownGraphs(of: host.id))
                if let sshNote { Text(sshNote).font(.callout).foregroundStyle(.secondary) }
            }
        } else {
            Text(missing).foregroundStyle(.secondary).panel()
        }
    }

    /// Where the values come from, and how old they are: they stop while the window is not in front.
    private var sshNote: String? {
        guard readsOverSsh(host: host) else { return nil }
        let read = model.shownSshRead(of: host.id)
        let time = read?.valuesAt.map { " at \($0.formatted(date: .omitted, time: .standard))" } ?? ""
        let problem = read?.problem.map { " The last try failed: \($0)" } ?? ""
        return "Read over SSH\(time), about every 15 seconds while this window is in front.\(problem)"
    }

    private var missing: String {
        if readsOverSsh(host: host) {
            guard let status = model.shownStatus(of: host.id) else { return "Checking the host…" }
            if !status.path.answers { return "Not available while the host does not answer." }
            if let problem = model.shownSshRead(of: host.id)?.problem { return "Not available over SSH: \(problem)" }
            if model.actionRoute(of: host) == nil { return "Checking the host…" }
            return "Reading the first values over SSH…"
        }
        if host.agentPort == nil, !host.isMac {
            return "Add an SSH name in Settings to read the vitals over SSH, or install the host agent and add its port."
        }
        guard host.agentPort != nil else { return "The vitals come from the host agent. This host has none in Settings." }
        guard let status = model.shownStatus(of: host.id) else { return "Checking the host…" }
        if !status.path.answers { return "Not available while the host does not answer." }
        if model.shownAgent(of: host.id)?.isConnected == true { return "Waiting for the first values…" }
        return "Not available: the host agent is not connected."
    }
}

/// The main values only. The tab has the others.
private struct VitalsGlance: View {
    let summaries: [VitalsSummary]
    let graphs: [VitalsGraph]

    /// The GPU shows even at 0 %, if the host has one.
    private static let main = ["CPU", "Memory", "GPU", "Disk", "Network"]

    var body: some View {
        let shown = summaries.filter { summary in
            !summary.lines.isEmpty
                && (Self.main.contains(summary.title) || summary.lines.contains(where: \.isAlmostFull))
        }
        VStack(alignment: .leading, spacing: 12) {
            if summaries.isEmpty {
                Text("Update the host agent to see vitals").foregroundStyle(.secondary)
            } else if shown.isEmpty {
                Text("Show all vitals").foregroundStyle(.secondary)
            }
            ForEach(shown, id: \.title) { summary in
                if summary.title != shown.first?.title { Divider() }
                section(summary)
            }
        }
        .panel()
    }

    @ViewBuilder
    private func section(_ summary: VitalsSummary) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            // The line without a label is the main one, such as the memory without the swap.
            if let line = summary.lines.first(where: \.label.isEmpty) {
                HStack(spacing: 8) {
                    SectionTitle(title: summary.title)
                    Spacer(minLength: 0)
                    // One line, so that a longer value does not move the graph below.
                    VitalsLineValue(line: line).fontWeight(.semibold).lineLimit(1).minimumScaleFactor(0.75)
                }
                .accessibilityElement(children: .combine)
                VitalsLineChart(line: line, graph: graph(of: line, in: summary), graphHeight: 28, showsScale: false)
            } else {
                SectionTitle(title: summary.title)
                ForEach(lines(of: summary), id: \.label) { line in
                    VitalsLineView(
                        line: line, graph: graph(of: line, in: summary), leads: false, graphHeight: 28,
                        showsScale: false)
                }
            }
        }
    }

    /// A host can have many disks and networks. One that is almost full always shows.
    /// Each GPU shows its usage, and its memory only when it is almost full.
    private func lines(of summary: VitalsSummary) -> [VitalsLine] {
        if summary.title == "GPU" {
            return summary.lines.filter { !$0.label.hasSuffix(": Memory") || $0.isAlmostFull }
        }
        return summary.lines.enumerated().filter { $0.offset < 2 || $0.element.isAlmostFull }.map(\.element)
    }

    private func graph(of line: VitalsLine, in summary: VitalsSummary) -> VitalsGraph? {
        graphs.first { $0.section == summary.title && $0.line == line.label }
    }
}
