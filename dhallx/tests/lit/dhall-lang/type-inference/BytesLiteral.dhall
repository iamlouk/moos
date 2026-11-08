-- RUN: %dhall --check %lang/tests/type-inference/success/unit/BytesLiteralA.dhall | FileCheck %s

-- CHECK: {{Bytes}}
