-- RUN: %dhall --parse %lang/tests/parser/success/unit/ToMapA.dhall | FileCheck %s

-- CHECK: {{toMap x}}
