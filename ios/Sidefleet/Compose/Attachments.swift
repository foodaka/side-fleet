import ImageIO
import PhotosUI
import SidefleetKit
import SwiftUI
import UniformTypeIdentifiers

/// Photos, screenshots and pasted pictures, made into something the control plane accepts. Photos are
/// written again on the way: smaller, as JPEG, and without where they were taken.
enum ImageImport {
    private static let longestSide = 2576

    static func normalize(_ data: Data, name: String) -> AttachedImage? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil), let raw = CGImageSourceGetType(source), let type = UTType(raw as String), type != .svg else { return nil }
        // Screenshots are PNG and carry no location: kept sharp, as they are.
        if type == .png, data.count < 4 * 1024 * 1024 { return AttachedImage(name: name, mediaType: "image/png", data: data) }
        if type == .gif, data.count <= Attachments.maxBytes { return AttachedImage(name: name, mediaType: "image/gif", data: data) }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true, kCGImageSourceThumbnailMaxPixelSize: longestSide,
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        let out = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(out, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(dest, image, [kCGImageDestinationLossyCompressionQuality: 0.85] as CFDictionary)
        guard CGImageDestinationFinalize(dest) else { return nil }
        return AttachedImage(name: name, mediaType: "image/jpeg", data: out as Data)
    }
}

/// The + at the left of a message box: photos, the camera, the clipboard.
struct AttachMenu: View {
    @Binding var images: [AttachedImage]
    /// Pictures are being fetched or made ready: sending waits for them.
    @Binding var loading: Bool
    @Environment(Stores.self) private var stores
    @State private var choosing = false
    @State private var shooting = false
    @State private var picked: [PhotosPickerItem] = []

    var body: some View {
        Menu {
            Button("Photos", systemImage: "photo.on.rectangle") { choosing = true }
            if UIImagePickerController.isSourceTypeAvailable(.camera) { Button("Take a photo", systemImage: "camera") { shooting = true } }
            if UIPasteboard.general.hasImages {
                Button("Paste image", systemImage: "doc.on.clipboard") {
                    add((UIPasteboard.general.images ?? []).compactMap(Self.data).map { ($0, "Pasted image") })
                }
            }
        } label: {
            Group {
                if loading { ProgressView().controlSize(.small) } else { Image(systemName: "plus").font(.system(size: 19, weight: .medium)) }
            }
            .foregroundStyle(SF.muted)
            .frame(width: SF.touch, height: SF.touch)
            .contentShape(Rectangle())
        }
        .accessibilityLabel("Attach images")
        .photosPicker(isPresented: $choosing, selection: $picked, maxSelectionCount: max(1, Attachments.maxCount - images.count), matching: .images)
        .onChange(of: picked) { _, items in
            guard !items.isEmpty else { return }
            loading = true
            Task {
                var found: [(Data, String)] = []
                for (i, item) in items.enumerated() {
                    if let data = try? await item.loadTransferable(type: Data.self) { found.append((data, "Photo \(i + 1)")) }
                }
                if found.count < items.count { stores.toasts.show("Could not read \(Format.plural(items.count - found.count, "photo"))", isError: true) }
                picked = []
                add(found)
            }
        }
        .fullScreenCover(isPresented: $shooting) {
            CameraView { image in
                shooting = false
                if let data = image?.jpegData(compressionQuality: 0.95) { add([(data, "Photo")]) }
            }
            .ignoresSafeArea()
        }
    }

    /// A photo carries which way up it is beside its pixels. PNG has nowhere to keep that; JPEG does.
    private static func data(_ image: UIImage) -> Data? { image.imageOrientation == .up ? image.pngData() : image.jpegData(compressionQuality: 0.95) }

    private func add(_ raw: [(Data, String)]) {
        loading = true
        Task {
            defer { loading = false }
            // Off the main thread: a dozen megapixels take a moment.
            let ready = await Task.detached(priority: .userInitiated) {
                raw.map { data, name in ImageImport.normalize(data, name: name) ?? AttachedImage(name: name, mediaType: "application/octet-stream", data: Data()) }
            }.value
            let skipped = Attachments.add(ready, to: &images)
            if !skipped.isEmpty { stores.toasts.show("Could not attach everything", detail: skipped.joined(separator: ". "), isError: true) }
        }
    }
}

private struct CameraView: UIViewControllerRepresentable {
    var onImage: (UIImage?) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(onImage: onImage) }

    func makeUIViewController(context: Context) -> UIImagePickerController {
        let c = UIImagePickerController()
        c.sourceType = .camera
        c.delegate = context.coordinator
        return c
    }

    func updateUIViewController(_ c: UIImagePickerController, context: Context) {}

    final class Coordinator: NSObject, UIImagePickerControllerDelegate, UINavigationControllerDelegate {
        let onImage: (UIImage?) -> Void
        init(onImage: @escaping (UIImage?) -> Void) { self.onImage = onImage }
        func imagePickerController(_ picker: UIImagePickerController, didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]) { onImage(info[.originalImage] as? UIImage) }
        func imagePickerControllerDidCancel(_ picker: UIImagePickerController) { onImage(nil) }
    }
}

/// Thumbnails of what's attached, each with a way to take it off.
struct AttachmentStrip: View {
    @Binding var images: [AttachedImage]

    var body: some View {
        if !images.isEmpty {
            ScrollView(.horizontal) {
                HStack(spacing: 10) {
                    ForEach(images) { image in
                        Thumbnail(image: image)
                            .overlay(alignment: .topTrailing) {
                                Button {
                                    Haptics.tap()
                                    withAnimation(.snappy) { images.removeAll { $0.id == image.id } }
                                } label: {
                                    Image(systemName: "xmark").font(.system(size: 9, weight: .bold)).foregroundStyle(.white).frame(width: 20, height: 20).background(.black.opacity(0.7), in: Circle())
                                        .frame(width: 34, height: 34, alignment: .center)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .offset(x: 11, y: -11)
                                .accessibilityLabel("Remove \(image.name)")
                            }
                            .transition(.scale(scale: 0.8).combined(with: .opacity))
                    }
                }
                .padding(.top, 6)
                .padding(.trailing, 10)
            }
            .scrollIndicators(.hidden)
            .scrollClipDisabled()
        }
    }

    private struct Thumbnail: View {
        var image: AttachedImage
        @State private var small: UIImage?

        var body: some View {
            ZStack {
                SF.fill
                if let small { Image(uiImage: small).resizable().aspectRatio(contentMode: .fill) }
            }
            .frame(width: 60, height: 60)
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SF.border))
            .accessibilityElement()
            .accessibilityLabel(image.name)
            .task(id: image.id) { small = await UIImage(data: image.data)?.byPreparingThumbnail(ofSize: CGSize(width: 180, height: 180)) }
        }
    }
}
