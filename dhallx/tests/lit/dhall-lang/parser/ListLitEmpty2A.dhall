-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitEmpty2A.dhall | FileCheck %s

-- CHECK: {{\[\] : List T}}
