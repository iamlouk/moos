-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalBuildFoldFusionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> Natural/fold x Natural \(\\x : Natural -> x \+ 1\) 0}}
