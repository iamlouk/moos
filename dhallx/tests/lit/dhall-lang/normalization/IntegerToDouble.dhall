-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerToDoubleA.dhall | FileCheck %s

-- CHECK: {{Integer/toDouble}}
