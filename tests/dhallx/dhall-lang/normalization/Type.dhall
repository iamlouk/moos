-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
