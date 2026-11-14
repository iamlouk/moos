-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/DoubleA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Double}}
