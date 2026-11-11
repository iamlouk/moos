-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: Some 48879
Natural/fromHex (Natural/toHex 48879)
