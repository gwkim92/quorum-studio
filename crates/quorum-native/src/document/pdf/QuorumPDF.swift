// Built into quorum-native. Input is the selected file descriptor only.
// Output is a length-prefixed UTF-8 block, then up to three PNG blocks.
import PDFKit
import ImageIO
// Count marks, not text operators. Scans, image XObjects and shaded or
// vector-heavy graphics benefit from previews. Plain text needs none.
func graphical(_ page: CGPDFPage) -> Bool {
    guard let ops = CGPDFOperatorTableCreate() else { return false }
    defer { CGPDFOperatorTableRelease(ops) }
    for op in ["Do", "BI", "sh"] {
        CGPDFOperatorTableSetCallback(ops, op) { _, state in
            state?.assumingMemoryBound(to: Int.self).pointee = 8
        }
    }
    for op in ["f", "f*", "F", "S", "s", "B", "B*", "b", "b*"] {
        CGPDFOperatorTableSetCallback(ops, op) { _, state in
            state?.assumingMemoryBound(to: Int.self).pointee += 1
        }
    }
    let stream = CGPDFContentStreamCreateWithPage(page)
    defer { CGPDFContentStreamRelease(stream) }
    var marks = 0
    return withUnsafeMutablePointer(to: &marks) { count in
        let scanner = CGPDFScannerCreate(stream, ops, count)
        defer { CGPDFScannerRelease(scanner) }
        _ = CGPDFScannerScan(scanner)
        return count.pointee >= 8
    }
}

func writeBlock(_ data: Data) {
    var size = UInt32(data.count).bigEndian
    withUnsafeBytes(of: &size) { FileHandle.standardOutput.write(Data($0)) }
    FileHandle.standardOutput.write(data)
}

func render(_ page: CGPDFPage) -> Data? {
    let box = page.getBoxRect(.cropBox)
    guard box.width.isFinite, box.height.isFinite, !box.isEmpty else { return nil }
    let scale = 1280 / max(box.width, box.height)
    guard scale.isFinite else { return nil }
    let rotated = page.rotationAngle % 180 != 0
    let width = max(1, Int((rotated ? box.height : box.width) * scale))
    let height = max(1, Int((rotated ? box.width : box.height) * scale))
    guard let ctx = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                              bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                              bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return nil }
    let bounds = CGRect(x: 0, y: 0, width: width, height: height)
    ctx.setFillColor(CGColor(gray: 1, alpha: 1))
    ctx.fill(bounds)
    ctx.concatenate(page.getDrawingTransform(.cropBox, rect: bounds, rotate: 0,
                                             preserveAspectRatio: true))
    ctx.drawPDFPage(page)
    let png = NSMutableData()
    guard let image = ctx.makeImage(),
          let dest = CGImageDestinationCreateWithData(png, "public.png" as CFString, 1, nil)
    else { return nil }
    CGImageDestinationAddImage(dest, image, nil)
    guard CGImageDestinationFinalize(dest), png.length <= 6 * 1024 * 1024 else { return nil }
    return png as Data
}

var cpu = rlimit(rlim_cur: 5, rlim_max: 5)
var zero = rlimit(rlim_cur: 0, rlim_max: 0)
setrlimit(RLIMIT_CPU, &cpu)
setrlimit(RLIMIT_CORE, &zero)
// Darwin's address-space limit is advisory. Stop on excessive resident
// memory as well as the parent's wall-clock and output limits.
let monitor = DispatchSource.makeTimerSource(queue: .global(qos: .userInitiated))
monitor.schedule(deadline: .now(), repeating: .milliseconds(50))
monitor.setEventHandler {
    var stats = rusage()
    if getrusage(RUSAGE_SELF, &stats) == 0 && stats.ru_maxrss > 384 * 1024 * 1024 { _exit(66) }
}
monitor.resume()
let requested = Int(CommandLine.arguments.last ?? "") ?? 0
let input = FileHandle.standardInput.readDataToEndOfFile()
guard let pdf = PDFDocument(data: input) else { exit(64) }
if pdf.isLocked || pdf.isEncrypted { exit(65) }
guard pdf.pageCount > 0 else { exit(64) }

let byteLimit = 128 * 1024
var text = Data()
for index in 0..<min(pdf.pageCount, 100) {
    autoreleasepool {
        guard let value = pdf.page(at: index)?.string, !value.isEmpty else { return }
        if !text.isEmpty { text.append(10) }
        text.append(contentsOf: value.utf8.prefix(byteLimit - text.count))
    }
    if text.count >= byteLimit { break }
}
writeBlock(text)
let previews = min(requested, 3)
var sent = 0
if previews > 0 {
    for index in 0..<min(pdf.pageCount, 100) {
        autoreleasepool {
            guard let page = pdf.page(at: index), let ref = page.pageRef,
                  page.numberOfCharacters == 0 || graphical(ref),
                  let png = render(ref) else { return }
            writeBlock(png)
            sent += 1
        }
        if sent == previews { break }
    }
}
