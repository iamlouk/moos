-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalToIntegerA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural/toInteger}}
