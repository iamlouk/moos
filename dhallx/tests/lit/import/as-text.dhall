-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: "Hello, world!
./data/example.txt as Text
