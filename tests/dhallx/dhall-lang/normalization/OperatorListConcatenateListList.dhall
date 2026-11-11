-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorListConcatenateListListA.dhall | FileCheck %s

-- CHECK: {{\\T : Type -> \\x : T -> \\y : T -> \[x, y\]}}
