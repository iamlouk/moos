-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListBuildFoldFusionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> \\x : List T -> List/fold T x \(List T\) \(\\a : T -> \\as : List T -> \[a\] # as\) \(\[\] : List T\)}}
