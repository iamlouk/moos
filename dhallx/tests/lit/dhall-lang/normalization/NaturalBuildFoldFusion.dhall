-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalBuildFoldFusionA.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> Natural/fold x Natural \\x : Natural -> x \+ 1 0}}
