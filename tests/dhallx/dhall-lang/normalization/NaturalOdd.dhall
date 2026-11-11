-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalOddA.dhall | FileCheck %s

-- CHECK: {{Natural/odd}}
