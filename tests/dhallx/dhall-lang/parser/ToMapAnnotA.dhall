-- RUN: %dhall --parse %lang/tests/parser/success/unit/ToMapAnnotA.dhall | FileCheck %s

-- CHECK: {{toMap x : T}}
