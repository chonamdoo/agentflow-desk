package com.example.backend;

import org.junit.jupiter.api.Test;
import org.springframework.beans.factory.annotation.Autowired;
import org.springframework.boot.test.context.SpringBootTest;
import org.springframework.boot.test.web.client.TestRestTemplate;
import org.springframework.http.HttpStatus;
import org.springframework.http.ResponseEntity;
import static org.junit.jupiter.api.Assertions.assertEquals;

@SpringBootTest(webEnvironment = SpringBootTest.WebEnvironment.RANDOM_PORT)
public class ItemE2ETest {
    @Autowired
    private TestRestTemplate restTemplate;

    @Test
    public void testGetAndPostItems() {
        Item newItem = new Item(null, "E2E Item");
        ResponseEntity<Item> postRes = restTemplate.postForEntity("/items", newItem, Item.class);
        assertEquals(HttpStatus.CREATED, postRes.getStatusCode());

        ResponseEntity<Item[]> getRes = restTemplate.getForEntity("/items", Item[].class);
        assertEquals(HttpStatus.OK, getRes.getStatusCode());
        assertEquals(1, getRes.getBody().length);
        assertEquals("E2E Item", getRes.getBody()[0].getName());
    }
}
