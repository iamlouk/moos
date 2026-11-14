-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorListConcatenateListListA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> \\x : T -> \\y : T -> \[x, y\]}}
