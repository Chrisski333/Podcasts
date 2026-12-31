// swift-tools-version:5.5
// CarPlay part of the iOS version (since 3.5.4, see Sources/PodcastsCarPlay/CarPlay.swift and src-tauri/src/carplay.rs). Built and linked
// into the app by build.rs (tauri_utils::build::link_apple_library) when the target is iOS.
import PackageDescription

let package = Package(
    name: "PodcastsCarPlay",
    platforms: [.iOS(.v13)],
    products: [.library(name: "PodcastsCarPlay", type: .static, targets: ["PodcastsCarPlay"])],
    targets: [.target(name: "PodcastsCarPlay", path: "Sources/PodcastsCarPlay")]
)
