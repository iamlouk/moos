-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OptionalA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Optional}}
