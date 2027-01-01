import React, { useState } from "react"
import { View, Text, TouchableOpacity } from "react-native"
import { increment } from "./Counter"

export function App() {
  const [count, setCount] = useState(0)

  const handlePress = () => {
    setCount(increment(count))
  }

  return (
    <View testID="container">
      <Text testID="counter-text">Count: {count}</Text>
      <TouchableOpacity testID="increment-button" onPress={handlePress}>
        <Text>Increment</Text>
      </TouchableOpacity>
    </View>
  )
}
