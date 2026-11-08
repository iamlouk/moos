-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalToIntegerA.dhall | FileCheck %s

-- CHECK: {{Natural/toInteger}}
