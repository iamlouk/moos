-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> [{] a = x, b = x [}]}}
