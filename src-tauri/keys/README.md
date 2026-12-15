# Keys compiled into the launcher

- `handover-dev.pub`: the public half of the development minisign key that signs the hand-over's
  local test signal, in the updater's base64 format. Only development builds (`--features dev`)
  include it, and only they read the local signal. Its private half stays in the Keychain of the
  Mac that runs the test. While the file is empty, the development launcher accepts no signal, so
  the hand-over stays dormant there too.
