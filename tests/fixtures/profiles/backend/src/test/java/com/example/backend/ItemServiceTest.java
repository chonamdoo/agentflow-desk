package com.example.backend;

import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.mockito.Mockito;
import java.util.List;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.mockito.Mockito.when;

public class ItemServiceTest {
    private ItemRepository itemRepository;
    private ItemService itemService;

    @BeforeEach
    public void setUp() {
        itemRepository = Mockito.mock(ItemRepository.class);
        itemService = new ItemService(itemRepository);
    }

    @Test
    public void testGetAllItemsReturnsItems() {
        Item item = new Item(1L, "Widget");
        when(itemRepository.findAll()).thenReturn(List.of(item));
        List<Item> items = itemService.getAllItems();
        assertNotNull(items);
        assertEquals(1, items.size());
        assertEquals("Widget", items.get(0).getName());
    }
}
