-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalEvenA.dhall | FileCheck %s

-- CHECK: {{Natural/even}}
