-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: Some 255
Natural/fromHex "0xFF"
