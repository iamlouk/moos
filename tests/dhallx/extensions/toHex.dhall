-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: "ff"
Natural/toHex 255
