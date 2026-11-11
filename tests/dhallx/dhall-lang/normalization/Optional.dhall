-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OptionalA.dhall | FileCheck %s

-- CHECK: {{Optional}}
