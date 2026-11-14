-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> [{] a = x, b = x [}]}}
