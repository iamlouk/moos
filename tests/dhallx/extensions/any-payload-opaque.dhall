-- `Any/from` has no eval semantics: the application spine IS the payload,
-- so the payload type survives normalization (args still normalize).
-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: Any/from Natural 2
Any/from Natural (1 + 1)
