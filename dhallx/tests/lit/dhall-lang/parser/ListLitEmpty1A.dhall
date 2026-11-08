-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitEmpty1A.dhall | FileCheck %s

-- CHECK: {{\[\] : List List T}}
