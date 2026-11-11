-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordProjectionNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool, b : Bool, c : Bool [}] -> x\.[{] a, b [}]}}
