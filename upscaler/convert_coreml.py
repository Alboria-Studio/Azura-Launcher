"""Converts Real-ESRGAN x4plus to the Core ML model the macOS launcher ships.

Run by scripts/build-upscaler.sh when the launcher is built on a Mac, never on the player's machine:

    python convert_coreml.py <RealESRGAN_x4plus.pth> <out/RealESRGAN_x4plus.mlpackage>

The network is ESRGAN's RRDB generator as Real-ESRGAN's x4plus model uses it (64 features, 23
residual-in-residual dense blocks, 32 growth channels, two nearest-neighbour x2 upsamplings),
written out here so the conversion needs only PyTorch and coremltools. The weights are the author's
`params_ema`, unchanged. The model takes one tile of TILE x TILE pixels, planar RGB in 0..1, as
`input` and gives the tile four times larger as `output`; azura-upscale cuts a picture into such
tiles (upscaler/macos/azura-upscale.swift). Licence of the weights and the code: see
THIRD_PARTY_NOTICES.md.
"""

import sys

import coremltools as ct
import numpy as np
import torch
from torch import nn
from torch.nn import functional as F

# The tile side the Swift helper uses (kTile).
TILE = 128


class ResidualDenseBlock(nn.Module):
    def __init__(self, features=64, growth=32):
        super().__init__()
        self.conv1 = nn.Conv2d(features, growth, 3, 1, 1)
        self.conv2 = nn.Conv2d(features + growth, growth, 3, 1, 1)
        self.conv3 = nn.Conv2d(features + 2 * growth, growth, 3, 1, 1)
        self.conv4 = nn.Conv2d(features + 3 * growth, growth, 3, 1, 1)
        self.conv5 = nn.Conv2d(features + 4 * growth, features, 3, 1, 1)
        self.lrelu = nn.LeakyReLU(negative_slope=0.2)

    def forward(self, x):
        x1 = self.lrelu(self.conv1(x))
        x2 = self.lrelu(self.conv2(torch.cat((x, x1), 1)))
        x3 = self.lrelu(self.conv3(torch.cat((x, x1, x2), 1)))
        x4 = self.lrelu(self.conv4(torch.cat((x, x1, x2, x3), 1)))
        x5 = self.conv5(torch.cat((x, x1, x2, x3, x4), 1))
        return x5 * 0.2 + x


class RRDB(nn.Module):
    def __init__(self, features=64, growth=32):
        super().__init__()
        self.rdb1 = ResidualDenseBlock(features, growth)
        self.rdb2 = ResidualDenseBlock(features, growth)
        self.rdb3 = ResidualDenseBlock(features, growth)

    def forward(self, x):
        return self.rdb3(self.rdb2(self.rdb1(x))) * 0.2 + x


class RRDBNet(nn.Module):
    def __init__(self, features=64, blocks=23, growth=32):
        super().__init__()
        self.conv_first = nn.Conv2d(3, features, 3, 1, 1)
        self.body = nn.Sequential(*[RRDB(features, growth) for _ in range(blocks)])
        self.conv_body = nn.Conv2d(features, features, 3, 1, 1)
        self.conv_up1 = nn.Conv2d(features, features, 3, 1, 1)
        self.conv_up2 = nn.Conv2d(features, features, 3, 1, 1)
        self.conv_hr = nn.Conv2d(features, features, 3, 1, 1)
        self.conv_last = nn.Conv2d(features, 3, 3, 1, 1)
        self.lrelu = nn.LeakyReLU(negative_slope=0.2)

    def forward(self, x):
        feat = self.conv_first(x)
        feat = feat + self.conv_body(self.body(feat))
        feat = self.lrelu(self.conv_up1(F.interpolate(feat, scale_factor=2, mode="nearest")))
        feat = self.lrelu(self.conv_up2(F.interpolate(feat, scale_factor=2, mode="nearest")))
        return self.conv_last(self.lrelu(self.conv_hr(feat)))


def main(weights_path, out_path):
    network = RRDBNet()
    state = torch.load(weights_path, map_location="cpu", weights_only=True)
    network.load_state_dict(state.get("params_ema", state.get("params", state)), strict=True)
    network.eval()

    example = torch.rand(1, 3, TILE, TILE)
    with torch.no_grad():
        traced = torch.jit.trace(network, example)
        expected = network(example).numpy()

    model = ct.convert(
        traced,
        inputs=[ct.TensorType(name="input", shape=example.shape, dtype=np.float32)],
        outputs=[ct.TensorType(name="output", dtype=np.float32)],
        convert_to="mlprogram",
        minimum_deployment_target=ct.target.macOS13,
        compute_precision=ct.precision.FLOAT16,
    )
    model.author = "Xintao Wang (Real-ESRGAN, BSD-3-Clause); converted for the Azura launcher"
    model.short_description = "Real-ESRGAN x4plus, one 128x128 tile in, 512x512 out"
    model.save(out_path)

    # The converted model must give what PyTorch gives, to half precision.
    got = model.predict({"input": example.numpy()})["output"]
    error = float(np.abs(got - expected).max())
    print(f"converted {out_path}: largest difference from PyTorch {error:.4f}")
    if error > 0.05:
        sys.exit(f"the converted model differs from PyTorch by {error:.4f}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("usage: convert_coreml.py <RealESRGAN_x4plus.pth> <out.mlpackage>")
    main(sys.argv[1], sys.argv[2])
