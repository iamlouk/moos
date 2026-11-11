-- RUN: %dhall --parse %lang/tests/parser/success/unit/FieldQuotedA.dhall | FileCheck %s

-- CHECK: {{r\.x}}
