// CarPlay for the iOS version (since 3.5.4).
//
// The WebView plays the episodes; WebKit hands the Media Session of the UI (title, cover, position, play/pause/skip) to iOS, so the
// standard 'Now Playing' screen of CarPlay (CPNowPlayingTemplate) and the buttons of the car work by themselves. This file adds what an
// audio app shows on the screen of the car: a tab bar with three lists - 'Up Next', 'Continue listening' and the newest episodes of the
// subscriptions - like the browse lists of Android Auto. A tap on an episode plays it and opens 'Now Playing'.
//
// Data flow (all through C functions, see src-tauri/src/carplay.rs):
// - Rust -> Swift: podcasts_carplay_library(json) with { queue, continue, latest } (episodes: id, title, show, art, duration, position)
//   and podcasts_carplay_state(json) with the player state of the UI ({ playing, id, labels: { upNext, continue, latest, nothing } } -
//   the labels come from the translations of the UI, so this file needs none of its own).
// - Swift -> Rust: the callback registered with podcasts_carplay_register gets actions as JSON ({ action: 'playId', id } or
//   { action: 'state' }); Rust passes them to the UI as the event 'media:remote', the same way as the buttons of Android Auto.
//
// CarPlay shows the app only if Apple has granted the CarPlay audio entitlement to the developer account that signs it and the
// Info.plist declares the CarPlay scene with PodcastsCarPlaySceneDelegate (both added by .github/workflows/ios.yml when the repository
// variable IOS_CARPLAY is 'true'). Without them this code is linked but never used.

import CarPlay
import Foundation
import UIKit

public typealias PodcastsCarPlayCallback = @convention(c) (UnsafePointer<CChar>?) -> Void

/// Callback into Rust for the actions of CarPlay
private var actionCallback: PodcastsCarPlayCallback?

@_cdecl("podcasts_carplay_register")
public func podcastsCarPlayRegister(_ callback: PodcastsCarPlayCallback?) {
    actionCallback = callback
}

/// The way back to Rust, also for the quick actions and Siri (see Shortcuts.swift; available on every iOS version)
enum CarPlayBridge {
    /// Sends an action to the UI (through Rust, which passes it on as 'media:remote')
    static func send(_ action: [String: Any]) {
        guard let cb = actionCallback,
              let data = try? JSONSerialization.data(withJSONObject: action),
              let text = String(data: data, encoding: .utf8) else { return }
        text.withCString { cb($0) }
    }
}

@_cdecl("podcasts_carplay_library")
public func podcastsCarPlayLibrary(_ json: UnsafePointer<CChar>?) {
    guard let json = json else { return }
    let text = String(cString: json)
    guard #available(iOS 14.0, *) else { return }
    DispatchQueue.main.async { CarPlayModel.shared.setLibrary(text) }
}

@_cdecl("podcasts_carplay_state")
public func podcastsCarPlayState(_ json: UnsafePointer<CChar>?) {
    guard let json = json else { return }
    let text = String(cString: json)
    guard #available(iOS 14.0, *) else { return }
    DispatchQueue.main.async { CarPlayModel.shared.setState(text) }
}

/// The lists and the player state as the core and the UI sent them last (main thread only). (The templates used here - tab bar, list
/// items with progress - need iOS 14; the package itself is built for the deployment target of the app, which may be lower.)
@available(iOS 14.0, *)
final class CarPlayModel {
    static let shared = CarPlayModel()
    var lists: [String: [[String: Any]]] = [:]
    var state: [String: Any] = [:]
    weak var scene: PodcastsCarPlaySceneDelegate?
    /// covers already loaded (address -> picture) and those being loaded
    var images: [String: UIImage] = [:]
    var loading: Set<String> = []

    private func parse(_ text: String) -> [String: Any]? {
        guard let data = text.data(using: .utf8) else { return nil }
        return (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    }

    func setLibrary(_ text: String) {
        guard let v = parse(text) else { return }
        for key in ["queue", "continue", "latest"] {
            lists[key] = v[key] as? [[String: Any]] ?? []
        }
        scene?.reload()
    }

    func setState(_ text: String) {
        guard let v = parse(text) else { return }
        // (only what changes the lists: the playing episode, playing or not, the labels)
        let old = (state["id"] as? NSNumber, state["playing"] as? Bool, (state["labels"] as? [String: Any])?["upNext"] as? String)
        state = v
        let new = (state["id"] as? NSNumber, state["playing"] as? Bool, (state["labels"] as? [String: Any])?["upNext"] as? String)
        if old.0 != new.0 || old.1 != new.1 || old.2 != new.2 {
            scene?.reload()
        }
    }

    func label(_ key: String, _ fallback: String) -> String {
        ((state["labels"] as? [String: Any])?[key] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? fallback
    }

    /// Sends an action to the UI (through Rust)
    func send(_ action: [String: Any]) {
        CarPlayBridge.send(action)
    }

    /// Loads a cover once (web addresses only) and calls `done` on the main thread
    func image(_ url: String, _ done: @escaping (UIImage) -> Void) {
        if let img = images[url] { done(img); return }
        guard !loading.contains(url), let u = URL(string: url), u.scheme == "https" || u.scheme == "http" else { return }
        loading.insert(url)
        URLSession.shared.dataTask(with: u) { data, _, _ in
            let img = data.flatMap { UIImage(data: $0) }
            DispatchQueue.main.async {
                self.loading.remove(url)
                guard let img = img else { return }
                self.images[url] = img
                if self.images.count > 300 { self.images.removeAll() }
                done(img)
            }
        }.resume()
    }
}

/// The scene of CarPlay (named in the Info.plist as PodcastsCarPlaySceneDelegate)
@available(iOS 14.0, *)
@objc(PodcastsCarPlaySceneDelegate)
public final class PodcastsCarPlaySceneDelegate: UIResponder, CPTemplateApplicationSceneDelegate {
    private var controller: CPInterfaceController?
    private var templates: [(key: String, template: CPListTemplate)] = []
    /// the lists, their label in the UI, an English fallback and the symbol of their tab
    private let tabs: [(key: String, label: String, fallback: String, symbol: String)] = [
        ("queue", "upNext", "Up Next", "list.bullet"),
        ("continue", "continue", "Continue", "play.circle"),
        ("latest", "latest", "Latest", "clock"),
    ]

    public func templateApplicationScene(_ templateApplicationScene: CPTemplateApplicationScene,
                                         didConnect interfaceController: CPInterfaceController) {
        controller = interfaceController
        let model = CarPlayModel.shared
        model.scene = self
        templates = tabs.map { tab in
            let t = CPListTemplate(title: model.label(tab.label, tab.fallback), sections: [])
            t.tabTitle = model.label(tab.label, tab.fallback)
            t.tabImage = UIImage(systemName: tab.symbol)
            return (tab.key, t)
        }
        reload()
        interfaceController.setRootTemplate(CPTabBarTemplate(templates: templates.map { $0.template }), animated: false, completion: nil)
        // (asks the UI for its state: labels and the playing episode)
        model.send(["action": "state"])
    }

    public func templateApplicationScene(_ templateApplicationScene: CPTemplateApplicationScene,
                                         didDisconnectInterfaceController interfaceController: CPInterfaceController) {
        controller = nil
        templates = []
        if CarPlayModel.shared.scene === self { CarPlayModel.shared.scene = nil }
    }

    /// Draws the lists anew (after new lists or a new player state)
    func reload() {
        let model = CarPlayModel.shared
        let nothing = model.label("nothing", "Nothing here")
        for (key, template) in templates {
            if let tab = tabs.first(where: { $0.key == key }) { template.tabTitle = model.label(tab.label, tab.fallback) }
            template.emptyViewTitleVariants = [nothing]
            template.updateSections([CPListSection(items: (model.lists[key] ?? []).map(item))])
        }
    }

    /// Time as '1:05:00' or '12:34'
    private func clock(_ sec: Double) -> String {
        let t = max(0, Int(sec))
        return t >= 3600 ? String(format: "%ld:%02ld:%02ld", t / 3600, t / 60 % 60, t % 60) : String(format: "%ld:%02ld", t / 60, t % 60)
    }

    /// One episode of a list: title, podcast and the time left; a cover; marked while it plays; a tap plays it
    private func item(_ e: [String: Any]) -> CPListItem {
        let model = CarPlayModel.shared
        let id = (e["id"] as? NSNumber)?.int64Value ?? 0
        let duration = (e["duration"] as? NSNumber)?.doubleValue ?? 0
        let position = (e["position"] as? NSNumber)?.doubleValue ?? 0
        var detail = e["show"] as? String ?? ""
        if duration > 0 { detail += " · " + clock(max(0, duration - position)) }
        let it = CPListItem(text: e["title"] as? String ?? "", detailText: detail, image: nil)
        if let art = e["art"] as? String, !art.isEmpty {
            model.image(art) { [weak it] img in it?.setImage(img) }
        }
        let playingId = (model.state["id"] as? NSNumber)?.int64Value ?? 0
        it.isPlaying = playingId == id && (model.state["playing"] as? Bool ?? false)
        if duration > 0 && position > 0 { it.playbackProgress = CGFloat(min(1, position / duration)) }
        it.handler = { [weak self] _, completion in
            model.send(["action": "playId", "id": NSNumber(value: id)])
            self?.showNowPlaying()
            completion()
        }
        return it
    }

    /// Opens 'Now Playing' (if it is not open already)
    private func showNowPlaying() {
        guard let c = controller else { return }
        if c.topTemplate !== CPNowPlayingTemplate.shared {
            c.pushTemplate(CPNowPlayingTemplate.shared, animated: true, completion: nil)
        }
    }
}
