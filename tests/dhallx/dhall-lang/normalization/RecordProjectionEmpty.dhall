-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordProjectionEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : Bool [}] -> [{]=[}]}}
