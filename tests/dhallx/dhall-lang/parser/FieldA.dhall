-- RUN: %dhall --parse %lang/tests/parser/success/unit/FieldA.dhall | FileCheck %s

-- CHECK: {{r\.x}}
