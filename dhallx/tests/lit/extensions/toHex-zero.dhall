-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: "0"
Natural/toHex 0
