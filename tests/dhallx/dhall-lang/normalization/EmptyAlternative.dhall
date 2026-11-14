-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/EmptyAlternativeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
