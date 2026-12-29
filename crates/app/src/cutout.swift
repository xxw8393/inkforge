// cutout <w> <h> <in.rgba> <out.labels>
// 用 macOS Vision 找出前景主体，输出每像素一个字节：0 背景，1..N 主体编号。
import Foundation
import CoreGraphics
import CoreVideo
import Vision

func die(_ m: String) -> Never { FileHandle.standardError.write((m + "\n").data(using: .utf8)!); exit(1) }

let a = CommandLine.arguments
guard a.count == 5, let w = Int(a[1]), let h = Int(a[2]), var data = try? Data(contentsOf: URL(fileURLWithPath: a[3])), data.count == w * h * 4 else { die("usage") }
guard #available(macOS 14.0, *) else { die("需要 macOS 14 或更新") }
for i in stride(from: 3, to: data.count, by: 4) { data[i] = 255 }
let provider = CGDataProvider(data: data as CFData)!
let img = CGImage(width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue), provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)!

let handler = VNImageRequestHandler(cgImage: img, options: [:])
let req = VNGenerateForegroundInstanceMaskRequest()
do { try handler.perform([req]) } catch { die("\(error)") }
var label = [UInt8](repeating: 0, count: w * h)
var best = [Float](repeating: 0.5, count: w * h)
if let r = req.results?.first {
  for (k, inst) in r.allInstances.prefix(16).enumerated() {
    guard let buf = try? r.generateScaledMaskForImage(forInstances: IndexSet(integer: inst), from: handler) else { die("mask") }
    CVPixelBufferLockBaseAddress(buf, .readOnly)
    let row = CVPixelBufferGetBytesPerRow(buf), base = CVPixelBufferGetBaseAddress(buf)!
    guard CVPixelBufferGetWidth(buf) == w, CVPixelBufferGetHeight(buf) == h, CVPixelBufferGetPixelFormatType(buf) == kCVPixelFormatType_OneComponent32Float else { die("mask format") }
    for y in 0..<h {
      let p = (base + y * row).assumingMemoryBound(to: Float.self)
      for x in 0..<w where p[x] >= best[y * w + x] { best[y * w + x] = p[x]; label[y * w + x] = UInt8(k + 1) }
    }
    CVPixelBufferUnlockBaseAddress(buf, .readOnly)
  }
}
do { try Data(label).write(to: URL(fileURLWithPath: a[4])) } catch { die("\(error)") }
