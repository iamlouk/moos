-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerToDoubleA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Integer/toDouble}}
