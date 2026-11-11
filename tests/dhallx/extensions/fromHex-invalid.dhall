-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: None Natural
Natural/fromHex "zz"
