-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordProjectionEmptyA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool [}] -> [{]=[}]}}
