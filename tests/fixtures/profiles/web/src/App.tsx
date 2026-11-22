import React, { useState } from "react"

export function App() {
  const [items, setItems] = useState<string[]>(["Initial Item"])
  const [input, setInput] = useState("")

  const handleAdd = () => {
    if (input.trim().length > 0) {
      setItems([...items, input.trim()])
      setInput("")
    }
  }

  return (
    <div>
      <h1>Item List</h1>
      <input
        aria-label="item-input"
        value={input}
        onChange={(e) => setInput(e.target.value)}
      />
      <button aria-label="add-button" onClick={handleAdd}>
        Add Item
      </button>
      <ul aria-label="items-list">
        {items.map((item, index) => (
          <li key={index}>{item}</li>
        ))}
      </ul>
    </div>
  )
}
