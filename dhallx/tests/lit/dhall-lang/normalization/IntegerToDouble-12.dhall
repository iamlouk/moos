-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerToDouble-12A.dhall | FileCheck %s

-- CHECK: {{-12\.0}}
