# Third-party notices

The Azura Launcher's own code is source-available under the PolyForm Strict License 1.0.0 (see
[LICENSE](LICENSE)); its names and artwork are reserved (see [TRADEMARKS.md](TRADEMARKS.md)). It
builds on work by others, listed here with their licenses, which keep applying to that work.

## The launcher

The launcher is built with [Tauri](https://tauri.app) and depends on Rust crates and npm packages
listed in `src-tauri/Cargo.lock` and `package-lock.json`. The npm packages are build tools only;
the Rust crates compiled into the launcher are almost all under MIT or Apache License 2.0, plus a
few under BSD, Zlib, ISC, Unicode, Unlicense and MPL 2.0. The MPL 2.0 crates (`cssparser`,
`cssparser-macros`, `dtoa-short`, `option-ext` and `selectors`) are used unmodified; their source
is available on crates.io.

The launcher's fonts ship with their SIL Open Font License texts in `src/fonts/licenses/`.

## The level images' upscaler

The launcher upscales the game's own chapter and map pictures on the player's computer, as an
installation step, with Real-ESRGAN x4plus (`src-tauri/src/level_images.rs`). The pictures are
read from the player's copy of the game and never leave their computer; no game data ships with
the launcher. What ships, in `resources/upscaler/`:

- **Real-ESRGAN x4plus**, the model weights `RealESRGAN_x4plus.pth` by Xintao Wang
  (https://github.com/xinntao/Real-ESRGAN), BSD 3-Clause License, Copyright (c) 2021, Xintao Wang.
  The repository's licence names no separate terms for the released weights; they ship under its
  BSD 3-Clause terms while the author is asked to confirm. On macOS they ship converted to a
  Core ML model (`upscaler/convert_coreml.py`); on Linux and Windows as the author's own ncnn files.
- **realesrgan-ncnn-vulkan** (Linux and Windows), by Xintao Wang
  (https://github.com/xinntao/Real-ESRGAN-ncnn-vulkan), MIT License, Copyright (c) 2021 Xintao Wang,
  with code from realsr-ncnn-vulkan, MIT License, Copyright (c) 2019 nihui. It is shipped unmodified,
  as a separate program the launcher runs. It contains:
  - **ncnn** (https://github.com/Tencent/ncnn), BSD 3-Clause License, Copyright (C) 2017 Tencent,
    which includes code under the zlib License (Julien Pommier, Giovanni Garberoglio) and the
    BSD 2-Clause License;
  - **libwebp** (https://github.com/webmproject/libwebp), BSD 3-Clause style license, Copyright (c)
    2010, Google Inc., with Google's additional patent grant;
  - **stb** (https://github.com/nothings/stb), MIT License or public domain, Copyright (c) 2017
    Sean Barrett;
  - **dirent** (Windows only, https://github.com/tronkko/dirent), MIT License, Copyright (c)
    1998-2019 Toni Ronkko;
  - **glslang** (https://github.com/KhronosGroup/glslang), under the BSD, MIT and Apache 2.0
    licences of its LICENSE.txt.
  - **vcomp140.dll** (Windows only), Microsoft's OpenMP runtime from the Visual C++
    Redistributable, which the program loads, shipped unmodified beside it under the Microsoft
    Visual Studio redistribution terms.
- **azura-upscale** (macOS), the launcher's own helper that runs the Core ML model
  (`upscaler/macos/azura-upscale.swift`), under the launcher's licence.

The upscaled pictures are made by a machine-learning model: they enlarge the game's own pictures
without changing what they show.

### The upscaler's licence texts

The full licences of the upscaler's parts, as their authors publish them.

Real-ESRGAN, whose terms cover the x4plus weights (https://github.com/xinntao/Real-ESRGAN, `LICENSE`):

```text
BSD 3-Clause License

Copyright (c) 2021, Xintao Wang
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

realesrgan-ncnn-vulkan, with realsr-ncnn-vulkan (https://github.com/xinntao/Real-ESRGAN-ncnn-vulkan, `LICENSE`):

```text
The MIT License (MIT)

Copyright (c) 2021 Xintao Wang

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

------------------------
The following is the License of realsr-ncnn-vulkan

The MIT License (MIT)

Copyright (c) 2019 nihui

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

ncnn, with the third-party code it includes (https://github.com/Tencent/ncnn, `LICENSE.txt`):

```text
Tencent is pleased to support the open source community by making ncnn available.
Copyright (C) 2017 Tencent.  All rights reserved.
If you have downloaded a copy of the ncnn binary from Tencent, please note that the ncnn binary is licensed under the BSD 3-Clause License.
If you have downloaded a copy of the ncnn source code from Tencent, please note that ncnn source code is licensed under the BSD 3-Clause License, except for the third-party components listed below which are subject to different license terms.  Your integration of ncnn into your own projects may require compliance with the BSD 3-Clause License, as well as the other licenses applicable to the third-party components included within ncnn.
A copy of the BSD 3-Clause License is included in this file.

Other dependencies and licenses:

Open Source Software Licensed Under the zlib License:
The below software in this distribution may have been modified by Tencent (“Tencent Modifications”). All Tencent Modifications are Copyright (C) 2017 Tencent.
----------------------------------------------------------------------------------------
1. neon_mathfun.h
Copyright (C) 2011 Julien Pommier

2. sse_mathfun.h
Copyright (C) 2007 Julien Pommier

3. avx_mathfun.h
Copyright (C) 2012 Giovanni Garberoglio
Interdisciplinary Laboratory for Computational Science (LISC)
Fondazione Bruno Kessler and University of Trento
via Sommarive, 18
I-38123 Trento (Italy)


Terms of the zlib License:
---------------------------------------------------
Copyright (c) <year> <copyright holders>

This software is provided 'as-is', without any express or implied warranty. In no event will the authors be held liable for any damages arising from the use of this software.

Permission is granted to anyone to use this software for any purpose, including commercial applications, and to alter it and redistribute it freely, subject to the following restrictions:

1. The origin of this software must not be misrepresented; you must not claim that you wrote the original software. If you use this software in a product, an acknowledgment in the product documentation would be appreciated but is not required.
2. Altered source versions must be plainly marked as such, and must not be misrepresented as being the original software.
3. This notice may not be removed or altered from any source distribution.



Open Source Software Licensed Under the BSD 2-Clause License:
The below software in this distribution may have been modified by Tencent (“Tencent Modifications”). All Tencent Modifications are Copyright (C) 2017 Tencent.
----------------------------------------------------------------------------------------
1. squeezenet  1.1
Copyright (c) 2016 Forrest N. Iandola and Matthew W. Moskewicz and Khalid Ashraf and Song Han and William J. Dally and Kurt Keutzer
All rights reserved.

2. caffe.proto  master
All contributions by the University of California:
Copyright (c) 2014-2017 The Regents of the University of California (Regents)
All rights reserved.

All other contributions:
Copyright (c) 2014-2017, the respective contributors
All rights reserved.


Terms of the BSD 2-Clause License:
--------------------------------------------------------------------
Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.
Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.



Open Source Software Licensed Under the BSD 3-Clause License:
The below software in this distribution may have been modified by Tencent (“Tencent Modifications”). All Tencent Modifications are Copyright (C) 2017 Tencent.
----------------------------------------------------------------------------------------
1. android.toolchain.cmake  master
Copyright (c) 2010-2011, Ethan Rublee
Copyright (c) 2011-2014, Andrey Kamaev
All rights reserved.


Terms of the BSD 3-Clause License:
--------------------------------------------------------------------

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.
Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.
Neither the name of [copyright holder] nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## The player kit

Every published launcher bundles the player kit of its platform (`kit/` in its resources): what the
launcher needs to build the game on the player's machine. The kit is not part of this repository.
It is proprietary software of Alboria, built from the
private Azura runtime, and carries its own `LICENSE` and `THIRD_PARTY_NOTICES.md` with the licenses
of the third-party code in it (the ReXGlue SDK and the libraries it bundles).

## What every package carries

Every package of the launcher carries these notices in its `licenses` resource folder (on macOS,
`Azura Launcher.app/Contents/Resources/licenses/`):

- `LICENSE` and `THIRD_PARTY_NOTICES.md`, this repository's license and this file;
- `rust-crates.txt`, the license texts of every Rust crate compiled into it, generated from
  `Cargo.lock` by `scripts/generate-licenses.mjs` before each `tauri build`.

## Game

Gears of War, its code and its data belong to their owners. They are not part of the launcher or
the kit: the game is built on each player's machine from their own copy.
