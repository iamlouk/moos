-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextShowA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text/show}}
