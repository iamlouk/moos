-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
