// azura-upscale: enlarges one PNG picture four times with Real-ESRGAN x4plus, converted to Core ML.
//
// The launcher's level images' upscale (src-tauri/src/level_images.rs) runs it once per picture:
//
//   azura-upscale --model <RealESRGAN_x4plus.mlmodelc> --input <in.png> --output <out.png>
//
// Core ML runs the model on the GPU and the Neural Engine through Metal, so macOS needs neither
// Vulkan nor MoltenVK. The model takes tiles of a fixed size (kTile, see convert_coreml.py), so
// the picture is cut into overlapping tiles, each upscaled on its own, and the centre of each
// result is put back in place: the overlap hides the seams the tiles' edges would leave. Exits 0 on
// success; on failure prints the reason on standard error and exits 1.

import CoreGraphics
import CoreML
import Foundation
import ImageIO
import UniformTypeIdentifiers

/// The side of the model's square input, in pixels (convert_coreml.py fixes it).
let kTile = 128
/// The pixels each tile shares with its neighbours on every side.
let kOverlap = 12
/// The model's scale.
let kScale = 4

func fail(_ message: String) -> Never {
  FileHandle.standardError.write(("azura-upscale: " + message + "\n").data(using: .utf8)!)
  exit(1)
}

/// The value after `name` on the command line.
func argument(_ name: String) -> String {
  let arguments = CommandLine.arguments
  guard let index = arguments.firstIndex(of: name), index + 1 < arguments.count else {
    fail("missing \(name) (usage: --model <mlmodelc> --input <png> --output <png>)")
  }
  return arguments[index + 1]
}

/// An RGBA picture, 8 bits per channel, row by row.
struct Picture {
  var width: Int
  var height: Int
  var rgba: [UInt8]
}

func readPicture(_ path: String) -> Picture {
  guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
    let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
  else { fail("cannot read \(path)") }
  let width = image.width
  let height = image.height
  var rgba = [UInt8](repeating: 0, count: width * height * 4)
  let drawn = rgba.withUnsafeMutableBytes { buffer -> Bool in
    guard
      let context = CGContext(
        data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
        space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return false }
    context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
    return true
  }
  if !drawn { fail("cannot decode \(path)") }
  return Picture(width: width, height: height, rgba: rgba)
}

func writePicture(_ picture: Picture, _ path: String) {
  var rgba = picture.rgba
  let written = rgba.withUnsafeMutableBytes { buffer -> Bool in
    guard
      let context = CGContext(
        data: buffer.baseAddress, width: picture.width, height: picture.height, bitsPerComponent: 8,
        bytesPerRow: picture.width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
      let image = context.makeImage(),
      let destination = CGImageDestinationCreateWithURL(
        URL(fileURLWithPath: path) as CFURL, UTType.png.identifier as CFString, 1, nil)
    else { return false }
    CGImageDestinationAddImage(destination, image, nil)
    return CGImageDestinationFinalize(destination)
  }
  if !written { fail("cannot write \(path)") }
}

/// The starts of the tiles along a side of `length` pixels: every tile is kTile long, the last one
/// ends at the side's end, and neighbours overlap by at least 2 * kOverlap.
func tileStarts(_ length: Int) -> [Int] {
  if length <= kTile { return [0] }
  let step = kTile - 2 * kOverlap
  var starts: [Int] = []
  var start = 0
  while start + kTile < length {
    starts.append(start)
    start += step
  }
  starts.append(length - kTile)
  return starts
}

let modelPath = argument("--model")
let input = readPicture(argument("--input"))
let outputPath = argument("--output")

let configuration = MLModelConfiguration()
configuration.computeUnits = .all
let model: MLModel
do {
  model = try MLModel(contentsOf: URL(fileURLWithPath: modelPath), configuration: configuration)
} catch {
  fail("cannot load the model \(modelPath): \(error)")
}

// A picture smaller than a tile is padded by repeating its edge pixels, then cropped back.
let paddedWidth = max(input.width, kTile)
let paddedHeight = max(input.height, kTile)
func inputPixel(_ x: Int, _ y: Int, _ channel: Int) -> Float {
  let cx = min(x, input.width - 1)
  let cy = min(y, input.height - 1)
  return Float(input.rgba[(cy * input.width + cx) * 4 + channel]) / 255
}

let outWidth = input.width * kScale
let outHeight = input.height * kScale
var output = Picture(width: outWidth, height: outHeight, rgba: [UInt8](repeating: 255, count: outWidth * outHeight * 4))

let tile = try! MLMultiArray(shape: [1, 3, NSNumber(value: kTile), NSNumber(value: kTile)], dataType: .float32)
let plane = kTile * kTile
let xs = tileStarts(paddedWidth)
let ys = tileStarts(paddedHeight)
for (yi, ty) in ys.enumerated() {
  for (xi, tx) in xs.enumerated() {
    // The model's input: planar RGB in 0...1.
    let pointer = tile.dataPointer.assumingMemoryBound(to: Float.self)
    for y in 0..<kTile {
      for x in 0..<kTile {
        for channel in 0..<3 {
          pointer[channel * plane + y * kTile + x] = inputPixel(tx + x, ty + y, channel)
        }
      }
    }
    let result: MLFeatureProvider
    do {
      result = try model.prediction(from: MLDictionaryFeatureProvider(dictionary: ["input": MLFeatureValue(multiArray: tile)]))
    } catch {
      fail("the model failed on a tile: \(error)")
    }
    guard let upscaled = result.featureValue(for: "output")?.multiArrayValue else { fail("the model gave no output") }
    let strides = upscaled.strides.map { $0.intValue }
    // The part of the tile this one owns: up to half the overlap with each neighbour, all of it on
    // the picture's own edges.
    let left = xi == 0 ? 0 : (xs[xi - 1] + kTile + tx) / 2 - tx
    let top = yi == 0 ? 0 : (ys[yi - 1] + kTile + ty) / 2 - ty
    let right = xi == xs.count - 1 ? kTile : (tx + kTile + xs[xi + 1]) / 2 - tx
    let bottom = yi == ys.count - 1 ? kTile : (ty + kTile + ys[yi + 1]) / 2 - ty
    let values = upscaled.dataType == .float16 ? nil : upscaled.dataPointer.assumingMemoryBound(to: Float.self)
    for y in (top * kScale)..<(bottom * kScale) {
      let oy = ty * kScale + y
      if oy >= outHeight { break }
      for x in (left * kScale)..<(right * kScale) {
        let ox = tx * kScale + x
        if ox >= outWidth { break }
        for channel in 0..<3 {
          let index = channel * strides[1] + y * strides[2] + x * strides[3]
          let value: Float
          if let values {
            value = values[index]
          } else {
            value = Float(upscaled.dataPointer.assumingMemoryBound(to: Float16.self)[index])
          }
          output.rgba[(oy * outWidth + ox) * 4 + channel] = UInt8(max(0, min(255, (value * 255).rounded())))
        }
      }
    }
  }
}
// The game's level pictures are opaque; their alpha is kept full.
writePicture(output, outputPath)
