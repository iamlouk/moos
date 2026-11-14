-- RUN: %dhall --check %lang/tests/type-inference/success/unit/BytesLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bytes}}
