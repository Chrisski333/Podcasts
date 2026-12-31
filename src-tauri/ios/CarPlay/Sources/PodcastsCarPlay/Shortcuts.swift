// Quick actions of the app icon and Siri suggestions for the iOS version (since 3.5.5, see src-tauri/src/shortcuts.rs).
//
// - Quick actions (touch and hold the app icon): 'Continue listening', 'Latest episodes', 'Up Next'. The UI sends their labels in its
//   language (podcasts_shortcuts_set); they become UIApplication.shortcutItems.
// - Siri: every time the user uses one of these three places the UI 'donates' it (podcasts_shortcuts_donate) as an NSUserActivity that
//   may be predicted - iOS then offers it as a Siri suggestion and in the Shortcuts app, where the user can give it a phrase of their
//   own ('Hey Siri, continue my podcast'). The activity types are declared in NSUserActivityTypes (src-tauri/Info.ios.plist).
// - A chosen quick action or a continued activity goes to Rust through the same callback as CarPlay ({ action: 'shortcut', kind }).
//
// The app delegate of Tauri (tao) does not implement the two UIApplicationDelegate methods for this, so they are added to its class at
// the start (podcasts_shortcuts_install, called by Rust in the setup - before iOS delivers a quick action that launched the app). This
// only works while the app has no scene manifest for its main window: with the CarPlay scene (repository variable IOS_CARPLAY) iOS may
// deliver these to a scene delegate instead.

import Foundation
import Intents
import UIKit

private let kinds: Set<String> = ["continue", "latest", "queue"]
private let activityPrefix = "com.autevico.mediaverse.podcasts."

/// The current donated activity (kept so that iOS keeps it as the current one)
private var currentActivity: NSUserActivity?
/// Labels of the three places from the UI (for the titles of donated activities)
private var labels: [String: String] = [:]

private func deliver(_ kind: String) {
    guard kinds.contains(kind) else { return }
    CarPlayBridge.send(["action": "shortcut", "kind": kind])
}

@_cdecl("podcasts_shortcuts_install")
public func podcastsShortcutsInstall() {
    DispatchQueue.main.async {
        guard let delegate = UIApplication.shared.delegate else { return }
        let cls: AnyClass = type(of: delegate)
        // application(_:performActionFor:completionHandler:)
        let perform: @convention(block) (AnyObject, UIApplication, UIApplicationShortcutItem, @escaping (Bool) -> Void) -> Void = { _, _, item, done in
            deliver(item.type.replacingOccurrences(of: activityPrefix, with: ""))
            done(true)
        }
        let selPerform = NSSelectorFromString("application:performActionForShortcutItem:completionHandler:")
        if !class_addMethod(cls, selPerform, imp_implementationWithBlock(perform), "v@:@@@?") {
            NSLog("Podcasts: quick actions - the app delegate already handles them")
        }
        // application(_:continue:restorationHandler:) - Siri suggestions, shortcuts of the Shortcuts app, Spotlight
        let cont: @convention(block) (AnyObject, UIApplication, NSUserActivity, @escaping ([Any]?) -> Void) -> Bool = { _, _, activity, _ in
            guard activity.activityType.hasPrefix(activityPrefix) else { return false }
            deliver(String(activity.activityType.dropFirst(activityPrefix.count)))
            return true
        }
        let selCont = NSSelectorFromString("application:continueUserActivity:restorationHandler:")
        if !class_addMethod(cls, selCont, imp_implementationWithBlock(cont), "B@:@@@?") {
            NSLog("Podcasts: Siri activities - the app delegate already handles them")
        }
    }
}

/// The quick actions: JSON { items: [{ kind, label }] }
@_cdecl("podcasts_shortcuts_set")
public func podcastsShortcutsSet(_ json: UnsafePointer<CChar>?) {
    guard let json = json, let data = String(cString: json).data(using: .utf8),
          let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
          let items = obj["items"] as? [[String: Any]] else { return }
    DispatchQueue.main.async {
        var list: [UIApplicationShortcutItem] = []
        for it in items {
            guard let kind = it["kind"] as? String, kinds.contains(kind), let label = it["label"] as? String, !label.isEmpty else { continue }
            labels[kind] = label
            let icon: UIApplicationShortcutIcon = kind == "continue" ? .init(type: .play) : kind == "queue" ? .init(type: .add) : .init(type: .time)
            list.append(UIApplicationShortcutItem(type: activityPrefix + kind, localizedTitle: label, localizedSubtitle: nil, icon: icon, userInfo: nil))
        }
        UIApplication.shared.shortcutItems = list
    }
}

/// Donates one of the three places as a Siri suggestion: the kind as a C string
@_cdecl("podcasts_shortcuts_donate")
public func podcastsShortcutsDonate(_ kind: UnsafePointer<CChar>?) {
    guard let kind = kind.map({ String(cString: $0) }), kinds.contains(kind) else { return }
    DispatchQueue.main.async {
        let a = NSUserActivity(activityType: activityPrefix + kind)
        a.title = labels[kind] ?? kind
        a.isEligibleForSearch = true
        if #available(iOS 12.0, *) {
            a.isEligibleForPrediction = true
            a.persistentIdentifier = activityPrefix + kind
            a.suggestedInvocationPhrase = labels[kind]
        }
        currentActivity?.resignCurrent()
        currentActivity = a
        a.becomeCurrent()
    }
}
